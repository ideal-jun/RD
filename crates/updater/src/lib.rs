//! Only signed metadata can select an asset. Paths and origins are local constants.
#[cfg(test)]
mod tests;
use anyhow::{Context, Result, bail, ensure};
use ed25519_dalek::{Signature, VerifyingKey};
use reqwest::{Client, Response};
use semver::Version;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const RELEASES: &str = "https://github.com/ideal-jun/RD/releases";
const KEY: &[u8; 32] = include_bytes!("../release.pub");
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const MAX_SIZE: u64 = 512 * 1024 * 1024;

#[derive(Deserialize)]
struct Manifest {
    version: String,
    notes: String,
    assets: Vec<Asset>,
}
#[derive(Clone, Debug, Deserialize)]
struct Asset {
    name: String,
    size: u64,
    sha256: String,
}
#[derive(Clone, Debug)]
pub struct Release {
    version: String,
    notes: String,
    asset: Asset,
    installer: bool,
}
impl Release {
    pub fn version(&self) -> &str {
        &self.version
    }
    pub fn notes(&self) -> &str {
        &self.notes
    }
    pub fn size(&self) -> u64 {
        self.asset.size
    }
    pub fn installer(&self) -> bool {
        self.installer
    }
    pub fn page(&self) -> String {
        format!("{RELEASES}/tag/v{}", self.version)
    }
}
#[derive(Debug)]
pub struct Package {
    release: Release,
    path: PathBuf,
}
impl Package {
    pub fn path(&self) -> &Path {
        &self.path
    }
}
#[cfg(windows)]
fn installed_dir() -> Option<PathBuf> {
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};
    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(
            r"Software\Microsoft\Windows\CurrentVersion\Uninstall\dev.redisdesk.desktop_is1",
        )
        .ok()?;
    let dir = PathBuf::from(key.get_value::<String, _>("InstallLocation").ok()?);
    if !dir.is_absolute()
        || std::env::current_exe().ok()?.canonicalize().ok()?
            != dir.join("RD.exe").canonicalize().ok()?
    {
        return None;
    }
    Some(dir)
}
fn target() -> Result<(&'static str, bool)> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        #[cfg(windows)]
        ("windows", "x86_64") if installed_dir().is_some() => {
            Ok(("windows-x86_64-setup.exe", true))
        }
        ("windows", "x86_64") => Ok(("windows-x86_64.zip", false)),
        ("macos", "aarch64") => Ok(("macos-arm64.dmg", false)),
        ("macos", "x86_64") => Ok(("macos-x86_64.dmg", false)),
        ("linux", "x86_64") => Ok(("linux-x86_64.deb", false)),
        _ => bail!("Unsupported platform"),
    }
}

fn select(
    data: &[u8],
    sig: &[u8],
    key: &[u8; 32],
    current: &str,
    (suffix, installer): (&str, bool),
) -> Result<Option<Release>> {
    VerifyingKey::from_bytes(key)?
        .verify_strict(data, &Signature::from_slice(sig)?)
        .context("Invalid update signature")?;
    let Manifest {
        version,
        notes,
        assets,
    } = serde_json::from_slice(data)?;
    let next = Version::parse(&version)?;
    ensure!(
        next.pre.is_empty() && next.build.is_empty(),
        "Expected a stable version"
    );
    if next <= Version::parse(current)? {
        return Ok(None);
    }
    let name = format!("RD-v{version}-{suffix}");
    let mut matching = assets.into_iter().filter(|a| a.name == name);
    let asset = matching.next().context("Missing platform package")?;
    ensure!(
        matching.next().is_none()
            && (1..=MAX_SIZE).contains(&asset.size)
            && asset.sha256.len() == 64
            && asset.sha256.bytes().all(|c| c.is_ascii_hexdigit()),
        "Invalid package metadata"
    );
    Ok(Some(Release {
        version,
        notes,
        asset,
        installer,
    }))
}

fn client() -> Result<Client> {
    Ok(Client::builder()
        .https_only(true)
        .user_agent(concat!("RD/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .read_timeout(Duration::from_secs(30))
        .build()?)
}
async fn limited(response: Response, limit: usize) -> Result<Vec<u8>> {
    let mut res = response.error_for_status()?;
    let mut data = Vec::new();
    while let Some(chunk) = res.chunk().await? {
        ensure!(data.len() + chunk.len() <= limit, "Metadata too large");
        data.extend_from_slice(&chunk);
    }
    Ok(data)
}
pub async fn check() -> Result<Option<Release>> {
    let client = client()?;
    let get = |name: &str| {
        client
            .get(format!("{RELEASES}/latest/download/{name}"))
            .timeout(Duration::from_secs(25))
            .send()
    };
    let response = get("update.json").await?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        // Old releases predate signed updates. Never offer an unsigned download.
        let res = client
            .get(format!("{RELEASES}/latest"))
            .timeout(Duration::from_secs(20))
            .send()
            .await?
            .error_for_status()?;
        let tag = res
            .url()
            .path()
            .strip_prefix("/ideal-jun/RD/releases/tag/v")
            .context("No release tag")?;
        ensure!(
            Version::parse(tag)? <= Version::parse(CURRENT)?,
            "Missing signed update manifest"
        );
        return Ok(None);
    }
    let data = limited(response, 128 * 1024).await?;
    let sig = limited(get("update.json.sig").await?, 64).await?;
    select(&data, &sig, KEY, CURRENT, target()?)
}

fn verify_digest(asset: &Asset, size: u64, digest: Sha256) -> Result<()> {
    ensure!(
        size == asset.size && format!("{:x}", digest.finalize()) == asset.sha256,
        "Package verification failed"
    );
    Ok(())
}

pub async fn download(release: Release, mut progress: impl FnMut(u64)) -> Result<Package> {
    let asset = &release.asset;
    let dir = dirs::download_dir()
        .or_else(dirs::home_dir)
        .context("No download folder")?
        .join("RD");
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(&asset.name);
    if path.is_file() && !path.is_symlink() && verified_file(&path, asset).is_ok() {
        return Ok(Package { release, path });
    }
    let url = format!("{RELEASES}/download/v{}/{}", release.version, asset.name);
    let mut res = client()?
        .get(url)
        .timeout(Duration::from_secs(1800))
        .send()
        .await?
        .error_for_status()?;
    if let Some(size) = res.content_length() {
        ensure!(size == asset.size, "Unexpected download size")
    }
    let mut file = tempfile::NamedTempFile::new_in(&dir)?;
    let mut hash = Sha256::new();
    let mut count = 0;
    let mut tick = Instant::now();
    while let Some(chunk) = res.chunk().await? {
        count += chunk.len() as u64;
        ensure!(count <= asset.size, "Package too large");
        file.write_all(&chunk)?;
        hash.update(&chunk);
        if tick.elapsed() >= Duration::from_millis(100) {
            progress(count);
            tick = Instant::now();
        }
    }
    progress(count);
    verify_digest(asset, count, hash)?;
    file.as_file().sync_all()?;
    let path = persist(file, &path)?;
    Ok(Package { release, path })
}

// Keep an unrelated or damaged file intact while allowing a fresh download.
fn persist(mut file: tempfile::NamedTempFile, path: &Path) -> Result<PathBuf> {
    for i in 0..100 {
        let dest = if i == 0 {
            path.to_owned()
        } else {
            path.with_file_name(format!(
                "{i}-{}",
                path.file_name().unwrap().to_string_lossy()
            ))
        };
        match file.persist_noclobber(&dest) {
            Ok(_) => return Ok(dest),
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => file = e.file,
            Err(e) => return Err(e.error.into()),
        }
    }
    bail!("Too many copies in Downloads/RD")
}

fn verified_file(path: &Path, asset: &Asset) -> Result<std::fs::File> {
    let mut opts = std::fs::File::options();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // Hold the read handle through CreateProcess, excluding replacement or writes.
        opts.share_mode(1);
    }
    let mut f = opts.open(path)?;
    ensure!(f.metadata()?.len() == asset.size, "Wrong package size");
    let mut hash = Sha256::new();
    let size = std::io::copy(&mut f, &mut hash)?;
    verify_digest(asset, size, hash)?;
    Ok(f)
}

impl Package {
    pub fn install(&self) -> Result<()> {
        ensure!(self.release.installer, "Manual installation required");
        let _lock = verified_file(&self.path, &self.release.asset)?;
        #[cfg(windows)]
        {
            let dir = installed_dir().context("Installation path changed")?;
            std::process::Command::new(&self.path)
                .current_dir(std::env::temp_dir())
                .args([
                    "/SILENT",
                    "/NORESTART",
                    "/NOCLOSEAPPLICATIONS",
                    "/NORESTARTAPPLICATIONS",
                ])
                .arg(format!("/DIR={}", dir.display()))
                .arg(format!("/RDUPDATE={}", std::process::id()))
                .spawn()?;
            Ok(())
        }
        #[cfg(not(windows))]
        bail!("Manual installation required")
    }
}
