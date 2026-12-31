//! UI-independent connection profiles and production safeguards.
pub mod i18n;
use crate::i18n::tr;
use anyhow::{Result, bail, ensure};
use serde::{Deserialize, Serialize};

pub const APP_NAME: &str = "RD";

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Single,
    Sentinel,
    Cluster,
}
impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Single => tr("单实例"),
            Self::Sentinel => "Sentinel",
            Self::Cluster => "Cluster",
        }
    }
}
#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Profile {
    pub id: String,
    pub name: String,
    pub mode: Mode,
    pub address: String,
    pub db: u32,
    pub user: String,
    pub sentinel_user: String,
    pub service: String,
    pub tls: bool,
    pub ca: String,
    pub cert: String,
    pub cert_key: String,
    pub ssh: bool,
    pub jump: String,
    pub ssh_user: String,
    pub ssh_key: String,
    pub production: bool,
    pub remember: bool,
}
impl Profile {
    pub fn local() -> Self {
        Self {
            name: tr("本地 Redis").into(),
            address: "127.0.0.1:6379".into(),
            ..Default::default()
        }
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(!self.name.trim().is_empty(), tr("请输入连接名称"));
        ensure!(self.db <= i32::MAX as u32, tr("DB 编号过大"));
        for addr in self.address.split(',') {
            endpoint(addr)?;
        }
        if self.mode == Mode::Single {
            ensure!(!self.address.contains(','), tr("单实例只能设置一个地址"));
        }
        if self.mode == Mode::Cluster {
            ensure!(self.db == 0, tr("Cluster 仅支持 DB 0"));
        }
        if self.mode == Mode::Sentinel {
            ensure!(!self.service.trim().is_empty(), tr("请填写哨兵服务名"));
        }
        if self.ssh {
            ensure!(self.mode == Mode::Single, tr("仅单实例支持 SSH"));
            endpoint(&self.jump)?;
            ensure!(!self.ssh_user.is_empty(), tr("请输入 SSH 用户名"));
        }
        if self.tls {
            ensure!(
                self.cert.is_empty() == self.cert_key.is_empty(),
                tr("客户端证书与私钥必须配对")
            );
        }
        Ok(())
    }
}
#[derive(Clone, Default)]
pub struct Secrets {
    pub password: String,
    pub sentinel: String,
    pub ssh: String,
}
pub fn endpoint(addr: &str) -> Result<(String, u16)> {
    let Some((host, port)) = addr.trim().rsplit_once(':') else {
        bail!(tr("地址格式为 host:port"))
    };
    let host = host.trim_matches(['[', ']']);
    ensure!(
        !host.is_empty()
            && !host.contains(['@', '/', ' ', ','])
            && !host.chars().any(char::is_control),
        tr("主机名无效，请单独填写认证信息")
    );
    let port = port
        .parse::<std::num::NonZeroU16>()
        .map_err(|_| anyhow::anyhow!(tr("端口号应为 1 到 65535 之间的整数")))?
        .get();
    Ok((host.to_owned(), port))
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Risk {
    Read,
    Write,
    Confirm,
}
/// Deliberately conservative. Unknown commands can write, even when not in the core command set.
pub fn risk(parts: &[String]) -> Risk {
    let verb = parts
        .first()
        .map(|s| s.to_ascii_uppercase())
        .unwrap_or_default();
    match verb.as_str() {
        "GET" | "GETRANGE" | "MGET" | "STRLEN" | "HGET" | "HGETALL" | "HMGET" | "HKEYS"
        | "HVALS" | "HLEN" | "HSCAN" | "HEXISTS" | "TYPE" | "TTL" | "PTTL" | "EXISTS" | "SCAN"
        | "DBSIZE" | "PING" | "INFO" | "TIME" | "ECHO" | "SCARD" | "SMEMBERS" | "SSCAN"
        | "SISMEMBER" | "LRANGE" | "LLEN" | "LINDEX" | "ZRANGE" | "ZREVRANGE" | "ZCARD"
        | "ZSCORE" | "ZSCAN" | "XLEN" | "XRANGE" | "XREVRANGE" | "XINFO" | "XPENDING"
        | "JSON.GET" | "JSON.TYPE" | "ROLE" | "COMMAND" => Risk::Read,
        "SLOWLOG"
            if parts.get(1).is_some_and(|x| {
                x.eq_ignore_ascii_case("GET") || x.eq_ignore_ascii_case("LEN")
            }) =>
        {
            Risk::Read
        }
        "SET" | "HSET" | "SADD" | "ZADD" | "RPUSH" | "LPUSH" | "LSET" | "JSON.SET" | "XADD"
        | "INCR" | "INCRBY" | "DECR" | "APPEND" => Risk::Write,
        _ => Risk::Confirm,
    }
}
#[derive(Default)]
pub struct Guard {
    production: bool,
    unlocked: bool,
}
impl Guard {
    pub fn new(production: bool) -> Self {
        Self {
            production,
            unlocked: false,
        }
    }
    pub fn locked(&self) -> bool {
        self.production && !self.unlocked
    }
    pub fn unlock(&mut self) {
        self.unlocked = true
    }
    pub fn lock(&mut self) {
        self.unlocked = false
    }
    pub fn check(&self, risk: Risk, confirmed: bool) -> Result<()> {
        ensure!(
            risk == Risk::Read || !self.locked(),
            tr("生产环境只读，请先解锁")
        );
        ensure!(risk != Risk::Confirm || confirmed, tr("需要二次确认"));
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn guard() {
        let mut g = Guard::new(true);
        for cmd in [
            "FLUSHALL",
            "XREADGROUP",
            "SET",
            "getdel",
            "EVAL",
            "SLOWLOG",
            "unknown",
            "AUTH",
            "SORT",
        ] {
            assert!(g.check(risk(&[cmd.into()]), true).is_err());
        }
        assert!(g.check(risk(&["get".into()]), false).is_ok());
        g.unlock();
        assert!(g.check(risk(&["DEL".into()]), false).is_err());
        assert!(g.check(Risk::Confirm, true).is_ok());
        g.lock();
        assert!(g.check(Risk::Write, true).is_err());
    }
    #[test]
    fn profiles() {
        let mut p = Profile::local();
        p.validate().unwrap();
        p.db = u32::MAX;
        assert!(p.validate().is_err());
        p.db = 0;
        p.mode = Mode::Cluster;
        p.ssh = true;
        assert!(p.validate().is_err());
        assert!(endpoint("user:pw@host:6379").is_err());
        for addr in [
            "localhost:",
            "localhost:abc",
            "localhost:0",
            "localhost:65536",
        ] {
            assert!(endpoint(addr).unwrap_err().to_string().contains("端口号"));
        }
        assert_eq!(endpoint("[::1]:123").unwrap().0, "::1");
    }
}
