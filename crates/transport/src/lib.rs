//! A verified byte stream to one target. SSH is only valid in single-instance mode.
use anyhow::{Context, Result, ensure};
use desk_core::i18n::tr;
use desk_core::tf;
use desk_core::{Mode, Profile, Secrets, endpoint};
use russh::{
    client,
    keys::{self, PrivateKeyWithHashAlg, PublicKeyOrCertificate},
};
use std::{fs::File, io::BufReader, sync::Arc};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
};
use tokio_rustls::{
    TlsConnector,
    rustls::{self, RootCertStore, pki_types::ServerName},
};

pub trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}
pub type Stream = Box<dyn Io>;
struct KnownHost(String, u16);
impl client::Handler for KnownHost {
    type Error = russh::Error;
    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        Ok(keys::check_known_hosts(&self.0, self.1, &key.public_key()).unwrap_or(false))
    }
}
pub struct Tunnel {
    _session: client::Handle<KnownHost>,
}
fn reader(path: &str) -> Result<BufReader<File>> {
    Ok(BufReader::new(File::open(path).with_context(|| {
        tf!(
            "无法打开证书或密钥文件 {path}",
            "Cannot open certificate or key {path}"
        )
    })?))
}
fn tls_config(p: &Profile) -> Result<TlsConnector> {
    let mut roots = RootCertStore::empty();
    if p.ca.is_empty() {
        roots.add_parsable_certificates(rustls_native_certs::load_native_certs().certs);
    } else {
        for cert in rustls_pemfile::certs(&mut reader(&p.ca)?) {
            roots.add(cert?)?;
        }
    }
    ensure!(!roots.is_empty(), tr("未找到受信任的 CA 证书"));
    let cfg = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()?
    .with_root_certificates(roots);
    let cfg = if p.cert.is_empty() {
        cfg.with_no_client_auth()
    } else {
        let certs = rustls_pemfile::certs(&mut reader(&p.cert)?).collect::<std::io::Result<_>>()?;
        let key =
            rustls_pemfile::private_key(&mut reader(&p.cert_key)?)?.context(tr("私钥格式无效"))?;
        cfg.with_client_auth_cert(certs, key)?
    };
    Ok(TlsConnector::from(Arc::new(cfg)))
}
pub async fn connect(addr: &str, p: &Profile, s: &Secrets) -> Result<(Stream, Option<Tunnel>)> {
    let (host, port) = endpoint(addr)?;
    let (mut stream, tunnel): (Stream, _) = if p.ssh {
        ensure!(p.mode == Mode::Single, tr("多节点模式不支持 SSH"));
        let (jump, jport) = endpoint(&p.jump)?;
        let mut h = client::connect(
            Arc::new(client::Config::default()),
            (jump.as_str(), jport),
            KnownHost(jump.clone(), jport),
        )
        .await
        .context(tr("SSH 连接失败，请核对地址和 ~/.ssh/known_hosts 主机密钥"))?;
        let auth = if p.ssh_key.is_empty() {
            h.authenticate_password(&p.ssh_user, &s.ssh).await?
        } else {
            let key =
                keys::load_secret_key(&p.ssh_key, (!s.ssh.is_empty()).then_some(s.ssh.as_str()))?;
            let alg = h.best_supported_rsa_hash().await?.flatten();
            h.authenticate_publickey(&p.ssh_user, PrivateKeyWithHashAlg::new(Arc::new(key), alg))
                .await?
        };
        ensure!(auth.success(), tr("SSH 登录失败"));
        let ch = h
            .channel_open_direct_tcpip(host.as_str(), port.into(), "127.0.0.1", 0)
            .await
            .context(tr("跳板机无法访问 Redis"))?;
        (Box::new(ch.into_stream()), Some(Tunnel { _session: h }))
    } else {
        let tcp = TcpStream::connect((host.as_str(), port)).await?;
        tcp.set_nodelay(true)?;
        (Box::new(tcp), None)
    };
    if p.tls {
        let connector = tls_config(p)?;
        stream = Box::new(
            connector
                .connect(ServerName::try_from(host)?, stream)
                .await
                .context(tr("TLS 握手失败，请核对主机名与证书"))?,
        );
    }
    Ok((stream, tunnel))
}
