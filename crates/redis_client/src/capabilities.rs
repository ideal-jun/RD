//! Per data node, never per process or per Sentinel seed. Command availability
//! is independent of ACL permission. A denied probe means "unknown".
use super::*;

#[derive(Clone, Debug, Default)]
pub struct Capabilities {
    pub version: Option<String>,
    pub eval: Option<bool>,
    pub dump: Option<bool>,
    pub restore: Option<bool>,
    pub copy: Option<bool>,
    pub pexpiretime: Option<bool>,
    pub hpttl: Option<bool>,
    pub hsetex: Option<bool>,
    pub json_set: Option<bool>,
}

impl Capabilities {
    pub fn at_least(&self, major: u32, minor: u32) -> Option<bool> {
        let mut parts = self.version.as_ref()?.split('.');
        Some(
            (
                parts.next()?.parse::<u32>().ok()?,
                parts.next()?.parse::<u32>().ok()?,
            ) >= (major, minor),
        )
    }

    pub(super) async fn detect(conn: &mut Conn) -> Self {
        let mut info = cmd("INFO");
        info.arg("server");
        let verbs = [
            "COPY",
            "PEXPIRETIME",
            "HPTTL",
            "HSETEX",
            "JSON.SET",
            "EVAL",
            "DUMP",
            "RESTORE",
        ];
        let mut probe = cmd("COMMAND");
        probe.arg("INFO").arg(&verbs);
        let mut read = conn.clone();
        let (server, commands) = tokio::join!(
            info.query_async::<String>(&mut read),
            probe.query_async::<Vec<Value>>(conn)
        );
        let version = server.ok().and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("redis_version:").map(str::to_owned))
        });
        let supported = |name: &str| {
            let replies = commands.as_ref().ok()?;
            if replies.len() != verbs.len() {
                return None;
            }
            let i = verbs.iter().position(|verb| *verb == name)?;
            match replies.get(i)? {
                Value::Nil => Some(false),
                Value::Array(fields) if !fields.is_empty() => Some(true),
                _ => None,
            }
        };
        Self {
            version,
            copy: supported("COPY"),
            pexpiretime: supported("PEXPIRETIME"),
            hpttl: supported("HPTTL"),
            hsetex: supported("HSETEX"),
            json_set: supported("JSON.SET"),
            eval: supported("EVAL"),
            dump: supported("DUMP"),
            restore: supported("RESTORE"),
        }
    }
}
