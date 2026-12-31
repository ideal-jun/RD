//! Connections are scoped to one profile. No global address or tunnel map.
use anyhow::{Context, Result, bail, ensure};
use desk_core::i18n::tr;
use desk_core::tf;
use desk_core::{Mode, Profile, Secrets, endpoint};
use redis::{
    AsyncConnectionConfig, RedisConnectionInfo, Value, aio::MultiplexedConnection as Conn,
    cluster_routing::Slot, cmd,
};
use std::{
    collections::{BTreeMap, HashMap},
    time::Duration,
};
use tokio::time::timeout;
mod bulk;
mod capabilities;
pub use capabilities::Capabilities;
mod cli;
mod data;
mod databases;
mod peers;
mod pubsub;
mod recovery;
mod stream;
pub use recovery::*;
mod survey;
pub use bulk::*;
pub use data::*;
pub use databases::*;
pub use peers::*;
pub use pubsub::*;
pub use stream::*;
pub use survey::*;

struct Node {
    caps: Capabilities,
    conn: Conn,
    _ssh: Option<desk_transport::Tunnel>,
    driver: tokio::task::JoinHandle<()>,
}
impl Drop for Node {
    fn drop(&mut self) {
        self.driver.abort()
    }
}
fn connection_info(p: &Profile, s: &Secrets, sentinel: bool) -> RedisConnectionInfo {
    let (user, pass, db) = if sentinel {
        (&p.sentinel_user, &s.sentinel, 0)
    } else {
        (&p.user, &s.password, p.db)
    };
    let mut info = RedisConnectionInfo::default().set_db(db.into());
    if !user.is_empty() {
        info = info.set_username(user);
    }
    if !pass.is_empty() || !user.is_empty() {
        info = info.set_password(pass);
    }
    info
}
async fn dial(addr: &str, p: &Profile, s: &Secrets, sentinel: bool) -> Result<Node> {
    timeout(Duration::from_secs(9), async {
        let (stream, tunnel) = desk_transport::connect(addr, p, s).await?;
        let info = connection_info(p, s, sentinel);
        let cfg = AsyncConnectionConfig::new().set_response_timeout(Some(Duration::from_secs(6)));
        let (conn, driver) = Conn::new_with_config(&info, stream, cfg).await?;
        let mut node = Node {
            caps: Default::default(),
            conn,
            _ssh: tunnel,
            driver: tokio::spawn(driver),
        };
        cmd("PING").query_async::<String>(&mut node.conn).await?;
        Ok::<_, anyhow::Error>(node)
    })
    .await
    .map_err(anyhow::Error::from)
    .and_then(|result| result)
    .map_err(|e| dial_error(addr, sentinel, e))
}

fn dial_error(addr: &str, sentinel: bool, error: anyhow::Error) -> anyhow::Error {
    use std::io::ErrorKind;
    let io = error.downcast_ref::<std::io::Error>().map(|e| e.kind());
    let redis = error.downcast_ref::<redis::RedisError>();
    let reason = if io == Some(ErrorKind::TimedOut)
        || error.is::<tokio::time::error::Elapsed>()
        || redis.is_some_and(|e| e.is_timeout())
    {
        tr("连接超时，请检查网络和目标端口是否可达")
    } else if io == Some(ErrorKind::ConnectionRefused)
        || redis.is_some_and(|e| e.is_connection_refusal())
    {
        tr("连接被拒绝，请检查服务是否已启动、地址和端口是否正确")
    } else if redis.is_some_and(|e| {
        e.kind() == redis::ErrorKind::AuthenticationFailed
            || matches!(e.code(), Some("NOAUTH" | "WRONGPASS"))
            || e.detail() == Some("Authentication required.")
    }) {
        if sentinel {
            tr("哨兵认证失败，请检查哨兵用户和密码")
        } else {
            tr("Redis 认证失败，请检查 Redis 用户和密码")
        }
    } else if redis.is_some_and(|e| e.detail() == Some("DB index is out of range")) {
        tr("默认 DB 超出范围，请检查数据库编号")
    } else {
        return error.context(tf!("无法连接 {addr}", "Cannot connect to {addr}"));
    };
    anyhow::anyhow!("{addr} · {reason}")
}
pub fn display(v: &Value) -> String {
    match v {
        Value::Nil => "(nil)".into(),
        Value::Okay => "OK".into(),
        Value::Int(n) => n.to_string(),
        Value::BulkString(b) => String::from_utf8_lossy(b).into_owned(),
        Value::SimpleString(s) => s.clone(),
        Value::Array(a) | Value::Set(a) => a.iter().map(display).collect::<Vec<_>>().join("\n"),
        _ => format!("{v:?}"),
    }
}
fn array(v: &Value) -> Result<&[Value]> {
    if let Value::Array(items) = v {
        Ok(items)
    } else {
        bail!(tr("响应不是数组"))
    }
}
fn at(v: &Value, i: usize) -> Result<&Value> {
    array(v)?.get(i).context(tr("不完整的 Redis 响应"))
}
fn bytes(v: &Value) -> Result<Vec<u8>> {
    match v {
        Value::BulkString(b) => Ok(b.clone()),
        Value::SimpleString(s) => Ok(s.as_bytes().to_vec()),
        _ => bail!(tr("期望字符串响应")),
    }
}
fn parse_slots(v: Value, seed: &str) -> Result<HashMap<Slot, String>> {
    let mut map = HashMap::new();
    for range in array(&v)? {
        let start = display(at(range, 0)?).parse::<u16>()?;
        let end = display(at(range, 1)?).parse::<u16>()?;
        let target = at(range, 2)?;
        let mut host = display(at(target, 0)?);
        if host.is_empty() || host == "(nil)" {
            host = endpoint(seed)?.0
        }
        let addr = format!("{}:{}", host, display(at(target, 1)?));
        endpoint(&addr)?;
        for n in start..=end {
            map.insert(Slot::new(n).context(tr("分片槽位越界"))?, addr.clone());
        }
    }
    ensure!(!map.is_empty(), tr("集群未返回主节点"));
    Ok(map)
}
async fn primary(node: &mut Node) -> Result<()> {
    let role: Value = cmd("ROLE").query_async(&mut node.conn).await?;
    ensure!(display(at(&role, 0)?) == "master", tr("目标节点不是主节点"));
    Ok(())
}
#[derive(Default, Clone)]
pub struct Scan {
    pub node: usize,
    pub cursor: u64,
}
#[derive(Default, Clone, Copy)]
pub struct KeyStats {
    pub memory: Option<u64>,
    pub ttl_ms: Option<i64>,
}
pub struct Batch {
    pub keys: Vec<Vec<u8>>,
    pub kinds: HashMap<Vec<u8>, String>,
    pub next: Option<Scan>,
    pub warning: String,
}
#[derive(Clone, Default)]
pub struct Metrics {
    pub capabilities: Capabilities,
    pub node: String,
    pub key_counts: Option<BTreeMap<u32, u64>>,
    pub memory: u64,
    pub rss: Option<u64>,
    pub peak: Option<u64>,
    pub dataset: Option<u64>,
    pub overhead: Option<u64>,
    pub max_memory: Option<u64>,
    pub policy: String,
    pub fragmentation: Option<f64>,
    pub evicted: Option<u64>,
    pub clients: u64,
    pub ops: u64,
    pub error: String,
}
pub enum SlowEntry {
    Query {
        node: String,
        time: i64,
        micros: u64,
        command: String,
    },
    Empty(String),
    Error(String, String),
}
pub struct Client {
    p: Profile,
    s: Secrets,
    nodes: BTreeMap<String, Node>,
    slots: HashMap<Slot, String>,
    survey_scope: std::sync::Arc<()>,
    pub issues: Vec<String>,
}
impl Client {
    pub async fn open(p: Profile, s: Secrets) -> Result<Self> {
        p.validate()?;
        let mut errors = vec![];
        for addr in p.address.split(',').map(str::trim) {
            // A dial error already identifies the failing endpoint. Only
            // discovery errors need to be attributed to the seed here.
            let node = match dial(addr, &p, &s, p.mode == Mode::Sentinel).await {
                Ok(node) => node,
                Err(e) => {
                    errors.push(format!("{e:#}"));
                    continue;
                }
            };
            match Self::from_seed(&p, &s, addr, node).await {
                Ok(c) => return Ok(c),
                Err(e) => errors.push(format!("{addr} · {e:#}")),
            }
        }
        bail!("{}", errors.join(" / "))
    }
    async fn from_seed(p: &Profile, s: &Secrets, seed: &str, mut node: Node) -> Result<Self> {
        let mut c = Self {
            p: p.clone(),
            s: s.clone(),
            nodes: BTreeMap::new(),
            slots: HashMap::new(),
            survey_scope: Default::default(),
            issues: vec![],
        };
        match p.mode {
            Mode::Single => {
                c.nodes.insert(seed.into(), node);
            }
            Mode::Sentinel => {
                let target: Option<(String, u16)> = cmd("SENTINEL")
                    .arg("get-master-addr-by-name")
                    .arg(&p.service)
                    .query_async(&mut node.conn)
                    .await?;
                let (host, port) = target.context(tr("哨兵找不到该服务"))?;
                let addr = format!("{host}:{port}");
                let mut main = dial(&addr, p, s, false).await?;
                primary(&mut main).await?;
                c.nodes.insert(addr, main);
            }
            Mode::Cluster => {
                c.slots = parse_slots(
                    cmd("CLUSTER")
                        .arg("SLOTS")
                        .query_async(&mut node.conn)
                        .await?,
                    seed,
                )?;
                if c.slots.len() != 16384 {
                    c.issues.push(tr("部分槽位未分配").into());
                }
                let targets: std::collections::BTreeSet<_> = c.slots.values().cloned().collect();
                for addr in targets {
                    match dial(&addr, p, s, false).await {
                        Ok(n) => {
                            c.nodes.insert(addr, n);
                        }
                        Err(e) => c.issues.push(format!("{e:#}")),
                    }
                }
                ensure!(!c.nodes.is_empty(), "{}", c.issues.join(" / "));
            }
        };
        futures_util::future::join_all(c.nodes.values_mut().map(|node| async move {
            node.caps = Capabilities::detect(&mut node.conn).await;
        }))
        .await;
        Ok(c)
    }
    pub fn capabilities(&self, key: &[u8]) -> Result<&Capabilities> {
        self.nodes
            .get(&self.address(key)?)
            .map(|n| &n.caps)
            .context(tr("未连接"))
    }
    pub fn addresses(&self) -> Vec<String> {
        self.nodes.keys().cloned().collect()
    }
    fn address(&self, k: &[u8]) -> Result<String> {
        if self.p.mode == Mode::Cluster {
            self.slots
                .get(&Slot::for_key(k))
                .cloned()
                .context(tr("没有可用的目标分片"))
        } else {
            self.nodes.keys().next().cloned().context(tr("未连接"))
        }
    }
    pub async fn ping(&mut self) -> Result<()> {
        if self.p.mode == Mode::Cluster {
            // PING still succeeds on a demoted primary. Let the worker relock
            // and rediscover the full slot map instead of scanning both copies.
            futures_util::future::try_join_all(self.nodes.values_mut().map(|n| async move {
                let (ping, role): (redis::RedisResult<String>, redis::RedisResult<Value>) =
                    redis::pipe()
                        .cmd("PING")
                        .cmd("ROLE")
                        .ignore_errors()
                        .query_async(&mut n.conn)
                        .await?;
                ping?;
                match role {
                    Ok(role) => ensure!(display(at(&role, 0)?) == "master", tr("集群主节点已变更")),
                    // An account may be able to browse without ROLE permission.
                    Err(e) if matches!(e.code(), Some("NOPERM" | "ERR")) => (),
                    Err(e) => return Err(e.into()),
                }
                Ok::<_, anyhow::Error>(())
            }))
            .await?;
        } else {
            let n = self.nodes.values_mut().next().context(tr("未连接"))?;
            cmd("PING").query_async::<String>(&mut n.conn).await?;
            if self.p.mode == Mode::Sentinel {
                primary(n).await?;
            }
        }
        Ok(())
    }
    async fn conn(&mut self, key: &[u8]) -> Result<Conn> {
        if self.p.mode != Mode::Cluster {
            return Ok(self
                .nodes
                .values()
                .next()
                .context(tr("未连接"))?
                .conn
                .clone());
        }
        let addr = self.address(key)?;
        let n = self
            .nodes
            .get_mut(&addr)
            .with_context(|| tf!("目标节点 {addr} 不可达", "Node {addr} unreachable"))?;
        if let Err(e) = cmd("TYPE")
            .arg(key)
            .query_async::<String>(&mut n.conn)
            .await
        {
            if let Some((target, _)) = e.redirect_node() {
                let target = target.to_string();
                ensure!(e.code() == Some("MOVED"), tr("分片正在迁移，请稍后刷新"));
                if !self.nodes.contains_key(&target) {
                    let mut node = dial(&target, &self.p, &self.s, false).await?;
                    node.caps = Capabilities::detect(&mut node.conn).await;
                    self.nodes.insert(target.clone(), node);
                }
                self.slots.insert(Slot::for_key(key), target.clone());
                return Ok(self.nodes[&target].conn.clone());
            }
            return Err(e.into());
        }
        Ok(n.conn.clone())
    }
    /// Optional metadata for one viewport. ACL failures are independent per
    /// command, and never affect browsing or cause a retry of the scan.
    pub async fn key_stats(&mut self, keys: Vec<Vec<u8>>) -> Vec<(Vec<u8>, KeyStats)> {
        let mut groups = HashMap::<String, Vec<Vec<u8>>>::new();
        for key in keys.into_iter().take(64) {
            if let Ok(node) = self.address(&key) {
                groups.entry(node).or_default().push(key);
            }
        }
        let mut out = Vec::new();
        for (addr, keys) in groups {
            let Some(node) = self.nodes.get_mut(&addr) else {
                continue;
            };
            let mut pipe = redis::pipe();
            for key in &keys {
                pipe.cmd("MEMORY")
                    .arg("USAGE")
                    .arg(key)
                    .cmd("PTTL")
                    .arg(key);
            }
            let data: redis::RedisResult<Vec<redis::RedisResult<Value>>> =
                pipe.ignore_errors().query_async(&mut node.conn).await;
            let mut replies = data.unwrap_or_default().into_iter();
            for key in keys {
                let memory = replies
                    .next()
                    .and_then(Result::ok)
                    .and_then(|v| redis::from_redis_value::<u64>(v).ok());
                let ttl_ms = replies
                    .next()
                    .and_then(Result::ok)
                    .and_then(|v| redis::from_redis_value::<i64>(v).ok());
                out.push((key, KeyStats { memory, ttl_ms }));
            }
        }
        out
    }
    /// Literal keys (including Redis glob metacharacters) are routed to their
    /// owning shard. Never fall back to a database scan on a miss or ACL error.
    pub async fn lookup(&mut self, key: Vec<u8>, filter: &KeyFilter) -> Result<Batch> {
        let mut conn = self.conn(&key).await?;
        let (raw, ttl) = if filter.expiration == ExpirationFilter::Any {
            (
                cmd("TYPE")
                    .arg(&key)
                    .query_async::<String>(&mut conn)
                    .await?,
                None,
            )
        } else {
            let (raw, seconds): (String, i64) = redis::pipe()
                .cmd("TYPE")
                .arg(&key)
                .cmd("TTL")
                .arg(&key)
                .query_async(&mut conn)
                .await?;
            (raw, Some(seconds))
        };
        let kind = data::kind(&raw);
        let mut batch = Batch {
            keys: vec![],
            kinds: HashMap::new(),
            next: None,
            warning: String::new(),
        };
        if filter.accepts(&kind, ttl) {
            batch.kinds.insert(key.clone(), kind);
            batch.keys.push(key);
        }
        Ok(batch)
    }

    pub async fn scan(&mut self, pattern: &str, page: Scan) -> Result<Batch> {
        self.scan_filtered(pattern, page, &KeyFilter::default())
            .await
    }
    pub async fn scan_filtered(
        &mut self,
        pattern: &str,
        mut page: Scan,
        filter: &KeyFilter,
    ) -> Result<Batch> {
        let names = self.addresses();
        let mut keys = vec![];
        let mut kinds = HashMap::new();
        let mut warnings = self.issues.clone();
        for _ in 0..5 {
            let Some(name) = names.get(page.node) else {
                break;
            };
            let n = self
                .nodes
                .get_mut(name)
                .context(tr("节点已改变，请重新搜索"))?;
            let reply = cmd("SCAN")
                .arg(page.cursor)
                .arg("MATCH")
                .arg(if pattern.is_empty() { "*" } else { pattern })
                .arg("COUNT")
                .arg(256)
                .query_async::<(u64, Vec<Vec<u8>>)>(&mut n.conn)
                .await;
            match reply {
                Ok((cursor, rows)) => {
                    // COUNT is a hint. Small overruns should not cost another
                    // round trip. Limit each pipeline to 512 keys, including on
                    // servers that return the whole collection in one call.
                    let with_ttl = filter.expiration != ExpirationFilter::Any;
                    let mut rows = rows.into_iter();
                    keys.reserve(rows.len());
                    kinds.reserve(rows.len());
                    while !rows.as_slice().is_empty() {
                        let count = rows.len().min(512);
                        let mut pipe = redis::pipe();
                        for key in &rows.as_slice()[..count] {
                            pipe.cmd("TYPE").arg(key);
                            if with_ttl {
                                pipe.cmd("TTL").arg(key);
                            }
                        }
                        // Server errors stay associated with their individual
                        // commands. A denied TYPE must not hide a denied TTL.
                        let replies: Vec<redis::RedisResult<Value>> =
                            pipe.ignore_errors().query_async(&mut n.conn).await?;
                        let mut replies = replies.into_iter();
                        for key in rows.by_ref().take(count) {
                            let kind = match replies.next().context(tr("类型响应不完整"))? {
                                Ok(Value::SimpleString(mut raw)) => {
                                    raw.make_ascii_lowercase();
                                    if raw == "rejson-rl" {
                                        "json".to_owned()
                                    } else {
                                        raw
                                    }
                                }
                                Ok(raw) => data::kind(&redis::from_redis_value::<String>(raw)?),
                                Err(_) if filter.kinds.is_empty() => String::new(),
                                Err(e) => return Err(e).context(tr("类型筛选需要 TYPE 权限")),
                            };
                            let ttl = if with_ttl {
                                let v = replies
                                    .next()
                                    .context(tr("过期时间响应不完整"))?
                                    .context(tr("过期筛选需要 TTL 权限"))?;
                                Some(redis::from_redis_value::<i64>(v)?)
                            } else {
                                None
                            };
                            if filter.accepts(&kind, ttl) {
                                kinds.insert(key.clone(), kind);
                                keys.push(key);
                            }
                        }
                    }
                    page.cursor = cursor;
                }
                Err(e) if self.p.mode == Mode::Cluster => {
                    warnings.push(tf!("{name} 扫描失败 · {e}", "{name} scan failed · {e}"));
                    page.cursor = 0;
                }
                Err(e) => return Err(e.into()),
            }
            if page.cursor == 0 {
                page.node += 1;
            }
            if keys.len() >= 256 {
                break;
            }
        }
        Ok(Batch {
            keys,
            kinds,
            next: (page.node < names.len()).then_some(page),
            warning: warnings.join(" / "),
        })
    }
    /// A console command cannot change the editor's DB or leave a transaction open.
    pub async fn console(&self, args: &[String]) -> Result<String> {
        self.console_reply(args, false).await
    }
    pub async fn interactive(&self, args: &[String]) -> Result<String> {
        self.console_reply(args, true).await
    }
    async fn console_reply(&self, args: &[String], interactive: bool) -> Result<String> {
        let verb = args.first().context(tr("请输入命令"))?;
        ensure!(
            !verb.eq_ignore_ascii_case("SELECT"),
            tr("请通过工作区切换数据库")
        );
        let addr = if self.p.mode == Mode::Cluster
            && args.len() > 1
            && !matches!(
                verb.to_ascii_uppercase().as_str(),
                "CLUSTER"
                    | "INFO"
                    | "SLOWLOG"
                    | "SCAN"
                    | "COMMAND"
                    | "CONFIG"
                    | "CLIENT"
                    | "ACL"
                    | "ECHO"
                    | "PING"
            ) {
            self.address(args[1].as_bytes())?
        } else {
            self.addresses()[0].clone()
        };
        let mut n = dial(&addr, &self.p, &self.s, false).await?;
        let reply = cmd(verb)
            .arg(&args[1..])
            .query_async::<Value>(&mut n.conn)
            .await;
        let v = match reply {
            Err(e) if e.is_timeout() || e.is_io_error() => {
                bail!(crate::recovery::UnknownOutcome(
                    "未收到完整返回，结果未知，请核对后再操作"
                ))
            }
            Err(e) => return Err(e.into()),
            Ok(v) => v,
        };
        Ok(format!(
            "{addr}\n{}",
            if interactive {
                cli::render(&v)
            } else {
                display(&v)
            }
        ))
    }
    pub async fn metrics(&mut self) -> Vec<Metrics> {
        let cluster = self.p.mode == Mode::Cluster;
        futures_util::future::join_all(self.nodes.iter_mut().map(|(addr, n)| async move {
            let mut m = Metrics {
                node: addr.clone(),
                capabilities: n.caps.clone(),
                ..Default::default()
            };
            match cmd("INFO").query_async::<String>(&mut n.conn).await {
                Ok(s) => {
                    if !cluster && s.contains("# Keyspace") {
                        m.key_counts = Some(databases::key_counts(&s));
                    }
                    for l in s.lines() {
                        if let Some((name, v)) = l.split_once(':') {
                            let val = v.parse().unwrap_or_default();
                            match name {
                                "used_memory" => m.memory = val,
                                "used_memory_rss" => m.rss = v.parse().ok(),
                                "used_memory_peak" => m.peak = v.parse().ok(),
                                "used_memory_dataset" => m.dataset = v.parse().ok(),
                                "used_memory_overhead" => m.overhead = v.parse().ok(),
                                "maxmemory" => m.max_memory = v.parse().ok(),
                                "maxmemory_policy" => m.policy = v.to_string(),
                                "mem_fragmentation_ratio" => m.fragmentation = v.parse().ok(),
                                "evicted_keys" => m.evicted = v.parse().ok(),
                                "connected_clients" => m.clients = val,
                                "instantaneous_ops_per_sec" => m.ops = val,
                                _ => {}
                            }
                        }
                    }
                }
                Err(e) => m.error = e.to_string(),
            }
            m
        }))
        .await
    }
    pub async fn slowlog(&mut self) -> Vec<SlowEntry> {
        let mut rows = vec![];
        for (addr, n) in &mut self.nodes {
            match cmd("SLOWLOG")
                .arg("GET")
                .arg(50)
                .query_async::<Vec<Value>>(&mut n.conn)
                .await
            {
                Ok(list) => {
                    if list.is_empty() {
                        rows.push(SlowEntry::Empty(addr.clone()));
                    }
                    for item in list {
                        if let (Ok(ts), Ok(us), Ok(name)) = (
                            at(&item, 1),
                            at(&item, 2),
                            at(&item, 3).and_then(|x| at(x, 0)),
                        ) {
                            rows.push(SlowEntry::Query {
                                node: addr.clone(),
                                time: display(ts).parse().unwrap_or_default(),
                                micros: display(us).parse().unwrap_or_default(),
                                command: display(name).to_uppercase(),
                            })
                        }
                    }
                }
                Err(e) => rows.push(SlowEntry::Error(addr.clone(), e.to_string())),
            }
        }
        rows
    }
}

#[cfg(test)]
mod connection_tests {
    use super::dial_error;
    use std::io::{Error, ErrorKind};

    #[test]
    fn connection_hints_distinguish_timeouts_from_refusals() {
        let addr = "127.0.0.1:6363";
        for (kind, hint) in [
            (ErrorKind::TimedOut, "连接超时"),
            (ErrorKind::ConnectionRefused, "连接被拒绝"),
        ] {
            let err = dial_error(addr, false, Error::from(kind).into());
            let msg = format!("{err:#}");
            assert!(msg.contains(hint) && msg.contains("端口"));
            assert_eq!(msg.matches(addr).count(), 1);
        }
        let err = dial_error(addr, false, anyhow::anyhow!("SSH 登录失败"));
        assert!(format!("{err:#}").contains("SSH 登录失败"));
    }
}
