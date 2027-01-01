use super::*;
use ed25519_dalek::{Signer, SigningKey};

const SETUP: &str = "windows-x86_64-setup.exe";
fn signed(version: &str, suffix: &str) -> (Vec<u8>, [u8; 64], [u8; 32]) {
    let signer = SigningKey::from_bytes(&[17; 32]);
    let data=serde_json::to_vec(&serde_json::json!({
        "version":version,"notes":"New version",
        "assets":[{"name":format!("RD-v{version}-{suffix}"),"size":3,"sha256":format!("{:x}",Sha256::digest(b"abc"))}]
    })).unwrap();
    let sig = signer.sign(&data).to_bytes();
    (data, sig, signer.verifying_key().to_bytes())
}

#[test]
fn signed_stable_upgrade_only() {
    let (data, sig, key) = signed("1.10.0", SETUP);
    let release = select(&data, &sig, &key, "1.9.9", (SETUP, true))
        .unwrap()
        .unwrap();
    assert!(release.installer());
    assert_eq!(release.version(), "1.10.0");
    for current in ["1.10.0", "2.0.0"] {
        assert!(
            select(&data, &sig, &key, current, (SETUP, true))
                .unwrap()
                .is_none()
        );
    }
    for version in ["1.10.1-alpha", "1.11.0+build", "../1.0.2"] {
        let (data, sig, key) = signed(version, SETUP);
        assert!(select(&data, &sig, &key, "1.0.0", (SETUP, true)).is_err());
    }
}

#[test]
fn reject_tampering_and_wrong_platform() {
    let (mut data, sig, key) = signed("1.3.0", SETUP);
    assert!(select(&data, &sig, KEY, "1.0.0", (SETUP, true)).is_err());
    assert!(select(&data, &sig[..63], &key, "1.0.0", (SETUP, true)).is_err());
    assert!(select(&data, &sig, &key, "1.0.0", ("windows-x86_64.zip", false)).is_err());
    data.push(b' ');
    assert!(select(&data, &sig, &key, "1.0.0", (SETUP, true)).is_err());
}

#[test]
fn verify_again_after_download() {
    let (data, sig, key) = signed("2.0.0", SETUP);
    let r = select(&data, &sig, &key, "1.0.0", (SETUP, true))
        .unwrap()
        .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("setup");
    std::fs::write(&path, b"abc").unwrap();
    assert!(verified_file(&path, &r.asset).is_ok());
    for bad in [b"xyz".as_slice(), b"abcd", b"ab"] {
        std::fs::write(&path, bad).unwrap();
        assert!(verified_file(&path, &r.asset).is_err());
    }
}

#[test]
fn retry_preserves_conflicting_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("setup.exe");
    std::fs::write(&path, b"old").unwrap();
    let mut download = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
    download.write_all(b"new").unwrap();
    let saved = persist(download, &path).unwrap();
    assert_eq!(std::fs::read(path).unwrap(), b"old");
    assert_eq!(std::fs::read(saved).unwrap(), b"new");
}
