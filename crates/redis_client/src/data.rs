//! Adds and updates never reconstruct a collection from a partial page.
use super::*;
use desk_core::Risk;
use desk_core::i18n::tr;
use desk_core::tf;

pub const TYPES: [&str; 7] = ["string", "hash", "list", "set", "zset", "stream", "json"];
const PAGE: u64 = 50;
const PREVIEW: usize = 512 * 1024;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MemberMode {
    #[default]
    Browse,
    Exact,
    Value,
    Descending,
    Range,
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct Row {
    pub field: String,
    pub text: String,
    pub binary: bool,
    pub raw: Option<Vec<u8>>,
}
#[derive(Clone, Default)]
pub struct Document {
    pub key: Vec<u8>,
    pub kind: String,
    pub ttl: i64,
    pub rows: Vec<Row>,
    pub total: Option<u64>,
    pub next: Option<u64>,
    pub next_stream_id: Option<String>,
    pub cursor: u64,
    pub filter: String,
    pub mode: MemberMode,
    /// One-based positions, lowest and highest scores first, respectively.
    pub ranks: Option<(u64, u64)>,
    pub groups: Vec<String>,
    pub truncated: bool,
}
impl Document {
    pub fn previous_offset(&self) -> Option<u64> {
        (matches!(self.mode, MemberMode::Browse | MemberMode::Descending)
            && matches!(self.kind.as_str(), "list" | "zset"))
        .then(|| self.cursor.saturating_sub(PAGE))
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InsertAt {
    Head,
    Tail,
}
#[derive(Clone, PartialEq, Eq)]
pub enum Expiry {
    After(u64),
    Extend(u64),
    At(i64),
    Persist,
}
#[derive(Clone, PartialEq, Eq)]
pub enum Action {
    RenameKey(String),
    CloneKey(String),
    CopyToDb(Vec<u8>, u32),
    Expire(Expiry),
    Rename(String),
    Create,
    CreateRows(Vec<DraftRow>),
    PatchHash(Vec<HashEdit>),
    Update,
    Append,
    AppendRows(Vec<DraftRow>, InsertAt),
    Remove,
    Delete,
    GroupAdd,
    GroupDelete,
}
impl Action {
    pub fn is_create(&self) -> bool {
        matches!(self, Self::Create | Self::CreateRows(_))
    }
}

/// None means insert only. Never infer absence from a filtered page.
#[derive(Clone, PartialEq, Eq)]
pub struct HashEdit {
    pub field: String,
    pub original: Option<String>,
    pub value: String,
}

fn validate_patch(rows: &[HashEdit]) -> Result<()> {
    ensure!(
        (1..=1000).contains(&rows.len()),
        tr("一次可保存 1 到 1000 项")
    );
    let mut seen = std::collections::HashSet::new();
    let mut size = 0;
    for (i, r) in rows.iter().enumerate() {
        ensure!(
            !r.field.is_empty() && seen.insert(&r.field),
            tf!(
                "第 {} 行字段名为空或重复",
                "Missing or duplicate field on row {}",
                i + 1
            )
        );
        ensure!(
            r.value.len() <= PREVIEW && !r.value.contains(['\0', '\r']),
            tf!(
                "第 {} 行的值过大或含不支持的控制字符",
                "Row {} too large or contains control characters",
                i + 1
            )
        );
        size += r.field.len() + r.value.len();
        ensure!(
            size <= 8 * 1024 * 1024,
            tr("本批内容超过 8 MiB，请分批提交")
        );
    }
    Ok(())
}

// Redis 5 lacks SET KEEPTTL. Keep the TTL read and conditional write in
// one script inside WATCH/MULTI. Never resurrect an expired key or retry a write.
const UPDATE_STRING_5: &str = r#"
redis.replicate_commands()
local ttl = redis.call('PTTL', KEYS[1])
if ttl == -2 or ttl == 0 then return false end
if ttl == -1 then return redis.call('SET', KEYS[1], ARGV[1], 'XX') end
return redis.call('SET', KEYS[1], ARGV[1], 'XX', 'PX', ttl)
"#;

// SELECT is local to the script. RESTORE without REPLACE protects the
// destination, including when the two logical databases share a key name.
const COPY_LEGACY: &str = r#"
redis.replicate_commands()
local data = redis.call('DUMP',KEYS[1])
if not data then return -1 end
local ttl = redis.call('PTTL',KEYS[1])
if ttl == -2 or ttl == 0 then return -1 end
if ARGV[1] ~= '' then redis.call('SELECT',ARGV[1]) end
if redis.call('EXISTS',KEYS[2]) == 1 then return 0 end
redis.call('RESTORE',KEYS[2],math.max(0,ttl),data)
return 1
"#;

fn queue_copy(
    pipe: &mut redis::Pipeline,
    caps: &Capabilities,
    key: &[u8],
    target: &[u8],
    db: Option<u32>,
) -> Result<()> {
    if caps.at_least(6, 2) == Some(false) && caps.copy != Some(true) {
        ensure!(
            ![caps.eval, caps.dump, caps.restore].contains(&Some(false)),
            tf!(
                "旧版复制需要 EVAL、DUMP 和 RESTORE，未执行复制",
                "Legacy copy requires EVAL, DUMP and RESTORE. Nothing copied."
            )
        );
        pipe.cmd("EVAL")
            .arg(COPY_LEGACY)
            .arg(2)
            .arg(key)
            .arg(target)
            .arg(db.map(|d| d.to_string()).unwrap_or_default());
    } else {
        ensure!(
            caps.copy != Some(false),
            tf!(
                "服务器未提供 COPY，未执行复制",
                "COPY unavailable on server. Nothing copied."
            )
        );
        pipe.cmd("COPY").arg(key).arg(target);
        if let Some(db) = db {
            pipe.arg("DB").arg(db);
        }
    }
    Ok(())
}

async fn preserve_fields(
    c: &mut Conn,
    caps: &Capabilities,
    key: &[u8],
    names: &[&str],
) -> Result<bool> {
    if caps.hpttl != Some(true) && caps.at_least(7, 4) == Some(false) {
        return Ok(false);
    }
    let ttls = cmd("HPTTL")
        .arg(key)
        .arg("FIELDS")
        .arg(names.len())
        .arg(names)
        .query_async::<Vec<i64>>(c)
        .await
        .context(tf!(
            "无法检查字段过期时间，已取消保存",
            "Cannot check field expiry. Save canceled."
        ))?;
    ensure!(
        ttls.len() == names.len(),
        tr("未能读取全部字段，已取消保存")
    );
    let keep = ttls.iter().any(|ttl| *ttl >= 0);
    ensure!(
        !keep || caps.hsetex.or_else(|| caps.at_least(8, 0)) != Some(false),
        tf!(
            "保留字段过期时间需要 HSETEX（Redis 8.0+），未修改数据",
            "Keeping field expiry requires HSETEX (Redis 8.0+). No changes made."
        )
    );
    Ok(keep)
}

// One watched read of the entire write set, followed by one HSET/HSETEX.
// A conflict on any row leaves every field untouched, including new ones.
async fn queue_hash_patch(
    caps: &Capabilities,
    c: &mut Conn,
    pipe: &mut redis::Pipeline,
    key: &[u8],
    rows: &[HashEdit],
) -> Result<HashMap<String, Option<String>>> {
    let names: Vec<_> = rows.iter().map(|r| r.field.as_str()).collect();
    let values: Vec<Option<Vec<u8>>> = cmd("HMGET").arg(key).arg(&names).query_async(c).await?;
    ensure!(
        values.len() == rows.len(),
        tr("未能读取全部字段，已取消保存")
    );
    // Return the watched version for explicit per-row discard. Do not
    // rebase a pending edit just because a save attempt found a conflict.
    let mut conflicts = HashMap::new();
    let mut budget: usize = 8 * 1024 * 1024;
    for (edit, value) in rows.iter().zip(values) {
        if value.as_deref() == edit.original.as_deref().map(str::as_bytes) {
            continue;
        }
        let latest = value
            .filter(|v| edit.original.is_some() && v.len() <= PREVIEW.min(budget))
            .and_then(|v| String::from_utf8(v).ok())
            .filter(|v| !v.contains(['\0', '\r']));
        budget -= latest.as_ref().map_or(0, String::len);
        conflicts.insert(edit.field.clone(), latest);
    }
    if !conflicts.is_empty() {
        return Ok(conflicts);
    }
    let keep =
        rows.iter().any(|r| r.original.is_some()) && preserve_fields(c, caps, key, &names).await?;
    if keep {
        pipe.cmd("HSETEX")
            .arg(key)
            .arg("KEEPTTL")
            .arg("FIELDS")
            .arg(rows.len());
    } else {
        pipe.cmd("HSET").arg(key);
    }
    for r in rows {
        pipe.arg(&r.field).arg(&r.value);
    }
    Ok(conflicts)
}

/// Field/member and value/score. Lists and streams only use text; sets only use field.
#[derive(Clone, PartialEq, Eq)]
pub struct DraftRow {
    pub field: String,
    pub text: String,
}

fn message_pairs(text: &str) -> Result<Vec<[String; 2]>> {
    let pairs: Vec<[String; 2]> =
        serde_json::from_str(text).context(tr("请输入字段数组，例如 [[\"name\",\"value\"]]"))?;
    ensure!(!pairs.is_empty(), tr("消息不能为空"));
    Ok(pairs)
}

// Rust parses e.g. 1e-999 as zero, while Redis rejects it. EXEC does not
// roll back a subsequent ZREM after a failed ZADD. Reject underflow and
// send the parsed number, never an unchecked user-supplied score literal.
fn score(text: &str) -> Result<f64> {
    let value = text.parse::<f64>().context(tr("分数无效"))?;
    let mantissa = text.split(['e', 'E']).next().unwrap_or_default();
    let underflow = value == 0.0 && mantissa.bytes().any(|b| matches!(b, b'1'..=b'9'));
    ensure!(value.is_finite() && !underflow, tr("分数超出有效范围"));
    Ok(value)
}

/// Validate a complete draft before it can be submitted or written. Duplicates
/// in HSET/SADD/ZADD would otherwise silently collapse distinct editor rows.
pub fn validate_rows(kind: &str, rows: &[DraftRow]) -> Result<()> {
    ensure!(!rows.is_empty(), tr("请至少添加一行"));
    let mut seen = HashMap::new();
    for (i, row) in rows.iter().enumerate() {
        let n = i + 1;
        match kind {
            "hash" | "set" | "zset" => {
                let label = if kind == "hash" {
                    tr("字段名")
                } else {
                    tr("成员")
                };
                ensure!(
                    !row.field.is_empty(),
                    tf!("第 {n} 行请填写{label}", "Row {n} requires {label}")
                );
                if let Some(first) = seen.insert(&row.field, n) {
                    bail!(tf!(
                        "第 {n} 行{label}与第 {first} 行重复",
                        "Row {n} · {label} duplicates row {first}"
                    ));
                }
                if kind == "zset" {
                    score(&row.text).with_context(|| {
                        tf!("第 {n} 行分数须为有效数字", "Invalid score on row {n}")
                    })?;
                }
            }
            // Lists may contain repeated values and empty strings.
            "list" => {}
            "stream" => {
                message_pairs(&row.text).with_context(|| {
                    tf!(
                        "第 {n} 行须为非空的字段值对数组",
                        "Row {n} requires a non-empty array of field-value pairs"
                    )
                })?;
            }
            _ => bail!(tr("该类型不支持多行写入")),
        }
    }
    Ok(())
}

// The page being viewed may be filtered, stale or incomplete. Probe the actual
// fields on the watched connection, without reading possibly large Hash values.
async fn occupied(c: &mut Conn, key: &[u8], kind: &str, rows: &[DraftRow]) -> Result<Vec<usize>> {
    let op = match kind {
        "hash" => "HEXISTS",
        "set" => "SISMEMBER",
        "zset" => "ZSCORE",
        _ => return Ok(Vec::new()),
    };
    let mut checks = redis::pipe();
    for row in rows {
        checks.cmd(op).arg(key).arg(&row.field);
    }
    let values: Vec<Value> = checks.query_async(c).await?;
    ensure!(
        values.len() == rows.len(),
        tr("无法完成重复检查，已取消添加")
    );
    let mut conflicts = Vec::new();
    for (i, v) in values.iter().enumerate() {
        let exists = if kind == "zset" {
            !matches!(v, Value::Nil)
        } else {
            redis::from_redis_value::<bool>(v.clone())?
        };
        if exists {
            conflicts.push(i);
        }
    }
    Ok(conflicts)
}

fn queue_rows(
    pipe: &mut redis::Pipeline,
    key: &[u8],
    kind: &str,
    rows: &[DraftRow],
    position: InsertAt,
) -> Result<()> {
    // All commands, including the optional EXPIRE, run in the same watched
    // transaction. A stream needs one XADD per message to get a separate ID.
    let command = match kind {
        "hash" => "HSET",
        "list" if position == InsertAt::Head => {
            // LPUSH prepends one argument at a time. Keep the order visible in the draft.
            pipe.cmd("LPUSH").arg(key);
            for row in rows.iter().rev() {
                pipe.arg(&row.text);
            }
            return Ok(());
        }
        "list" => "RPUSH",
        "set" => "SADD",
        "zset" => "ZADD",
        "stream" => {
            for row in rows {
                queue_message(pipe, key, &row.text)?;
            }
            return Ok(());
        }
        _ => bail!(tr("该类型不支持多行写入")),
    };
    pipe.cmd(command).arg(key);
    for row in rows {
        match kind {
            "hash" => pipe.arg(&row.field).arg(&row.text),
            "list" => pipe.arg(&row.text),
            "set" => pipe.arg(&row.field),
            "zset" => pipe.arg(score(&row.text)?).arg(&row.field),
            _ => unreachable!(),
        };
    }
    Ok(())
}

fn queue_message(pipe: &mut redis::Pipeline, key: &[u8], text: &str) -> Result<()> {
    let pairs = message_pairs(text)?;
    pipe.cmd("XADD").arg(key).arg("*");
    for [field, value] in pairs {
        pipe.arg(field).arg(value);
    }
    Ok(())
}

#[derive(Clone)]
pub struct Change {
    pub action: Action,
    pub key: Vec<u8>,
    pub kind: String,
    pub field: String,
    pub text: String,
    pub original: Option<String>,
    pub ttl: Option<u64>,
}
impl Change {
    pub fn for_key(key: Vec<u8>, kind: String, action: Action) -> Self {
        Self {
            key,
            kind,
            action,
            field: String::new(),
            text: String::new(),
            original: None,
            ttl: None,
        }
    }
    pub fn risk(&self) -> Risk {
        match self.action {
            Action::Remove | Action::Delete | Action::GroupDelete | Action::PatchHash(_) => {
                Risk::Confirm
            }
            _ => Risk::Write,
        }
    }
}
pub enum Saved {
    Ttl(i64),
    Done,
    Emptied,
    Added(Added),
    Occupied(Vec<usize>),
    /// None for an insertion conflict or a deleted / non-editable field.
    HashConflicts(HashMap<String, Option<String>>),
    Changed(String),
    Conflict(String),
    Missing,
}

/// Position the next read using the actual RPUSH length or generated XADD id.
pub struct Added {
    pub count: usize,
    pub first: String,
}

impl Added {
    fn from_reply(kind: &str, rows: &[DraftRow], position: InsertAt, reply: &[Value]) -> Self {
        let first = match (kind, reply.first()) {
            ("list", _) if position == InsertAt::Head => "0".into(),
            ("list", Some(Value::Int(len))) => (len - rows.len() as i64).to_string(),
            ("stream", Some(id)) => display(id),
            _ => rows[0].field.clone(),
        };
        Self {
            count: rows.len(),
            first,
        }
    }

    pub fn page(&self, doc: &Document) -> (u64, String) {
        match doc.kind.as_str() {
            "list" => {
                let first = self.first.parse::<u64>().unwrap_or_default();
                (first / PAGE * PAGE, String::new())
            }
            "stream"
                if doc
                    .total
                    .is_none_or(|total| total + self.count as u64 > PAGE) =>
            {
                // Stream pagination uses the message ID as the actual range boundary.
                (doc.total.unwrap_or(1).max(1), self.first.clone())
            }
            _ => (0, String::new()),
        }
    }
}
fn contains_text(data: &[u8], needle: &str) -> bool {
    std::str::from_utf8(data).is_ok_and(|text| text.contains(needle))
}
fn row(field: Vec<u8>, value: Vec<u8>) -> Row {
    let binary = std::str::from_utf8(&field).is_err()
        || std::str::from_utf8(&value).is_err()
        || field.contains(&0)
        || value.contains(&0)
        || value.contains(&b'\r')
        || value.len() > PREVIEW;
    let field = String::from_utf8(field)
        .unwrap_or_else(|err| String::from_utf8_lossy(err.as_bytes()).into_owned());
    let (text, raw) = if binary {
        let text = hex(&value);
        let mut raw = value;
        if raw.len() > PREVIEW + 1 {
            raw.truncate(PREVIEW + 1);
            raw.shrink_to_fit();
        }
        (text, Some(raw))
    } else {
        (String::from_utf8(value).expect("validated UTF-8"), None)
    };
    Row {
        field,
        text,
        binary,
        raw,
    }
}
pub fn hex(data: &[u8]) -> String {
    const DIGITS: &[u8] = b"0123456789abcdef";
    let mut out = String::with_capacity(data.len().min(16384) * 3 + 4);
    for &b in data.iter().take(16384) {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push(DIGITS[usize::from(b >> 4)] as char);
        out.push(DIGITS[usize::from(b & 15)] as char);
    }
    if data.len() > 16384 {
        out.push_str(" …");
    }
    out
}

// Fetch the first batch and the optional count in one round trip. In a
// sparse search, subsequent batches reuse that count. A denied length
// command is harmless, a denied data command must propagate.
async fn collection_page<T: redis::FromRedisValue>(
    c: &mut Conn,
    query: redis::Cmd,
    key: &[u8],
    length: &str,
    total: &mut Option<u64>,
    first: bool,
) -> Result<T> {
    if !first {
        return Ok(query.query_async(c).await?);
    }
    let (rows, count): (redis::RedisResult<T>, redis::RedisResult<u64>) = redis::pipe()
        .add_command(query)
        .cmd(length)
        .arg(key)
        .ignore_errors()
        .query_async(c)
        .await?;
    *total = count.ok();
    Ok(rows?)
}
pub(super) fn kind(raw: &str) -> String {
    match raw.to_ascii_lowercase().as_str() {
        "rejson-rl" | "json" => "json".into(),
        x => x.into(),
    }
}
fn json_path(field: &str) -> &str {
    if field.is_empty() { "." } else { field }
}
async fn current(c: &mut Conn, key: &[u8], ty: &str, field: &str) -> Result<Option<Vec<u8>>> {
    let mut q = match ty {
        // Editable strings never exceed the preview limit. Do not download
        // an entire replacement when a small key has grown since it was read.
        "string" => {
            return Ok(cmd("GETRANGE")
                .arg(key)
                .arg(0)
                .arg(PREVIEW)
                .query_async(c)
                .await?);
        }
        "hash" => cmd("HGET"),
        "list" => cmd("LINDEX"),
        "zset" => cmd("ZSCORE"),
        "json" => cmd("JSON.GET"),
        "set" => {
            return Ok(cmd("SISMEMBER")
                .arg(key)
                .arg(field)
                .query_async::<bool>(c)
                .await?
                .then(|| field.as_bytes().to_vec()));
        }
        _ => bail!(tr("该类型不支持原地编辑")),
    };
    q.arg(key);
    q.arg(if ty == "json" {
        json_path(field)
    } else {
        field
    });
    Ok(q.query_async(c).await?)
}
impl Client {
    pub async fn pttl(&mut self, key: &[u8]) -> Result<i64> {
        let mut conn = self.conn(key).await?;
        Ok(cmd("PTTL").arg(key).query_async(&mut conn).await?)
    }
    pub async fn document(
        &mut self,
        key: Vec<u8>,
        cursor: u64,
        filter: String,
    ) -> Result<Document> {
        self.read_page(key, cursor, filter, MemberMode::Browse)
            .await
    }

    pub async fn read_page(
        &mut self,
        key: Vec<u8>,
        cursor: u64,
        filter: String,
        mode: MemberMode,
    ) -> Result<Document> {
        let mut c = self.conn(&key).await?;
        let (ty, ttl): (String, i64) = redis::pipe()
            .cmd("TYPE")
            .arg(&key)
            .cmd("TTL")
            .arg(&key)
            .query_async(&mut c)
            .await?;
        let mut doc = Document {
            kind: kind(&ty),
            ttl,
            cursor,
            filter: filter.clone(),
            mode,
            ..Default::default()
        };
        use MemberMode::{Browse, Descending, Exact, Range, Value as ByValue};
        let mut next = None;
        let ty = doc.kind.as_str();
        ensure!(ty != "none", tr("Key 已不存在"));
        ensure!(
            matches!(
                (ty, mode),
                (_, Browse)
                    | ("hash" | "set" | "list" | "zset", Exact)
                    | ("hash" | "list", ByValue)
                    | ("zset", Descending)
                    | ("stream", Range)
            ),
            tr("Key 类型已变化，请清空筛选后刷新")
        );
        match ty {
            "zset" if mode == Exact => {
                let (score, rank, reverse): (Option<Vec<u8>>, Option<u64>, Option<u64>) =
                    redis::pipe()
                        .cmd("ZSCORE")
                        .arg(&key)
                        .arg(&filter)
                        .cmd("ZRANK")
                        .arg(&key)
                        .arg(&filter)
                        .cmd("ZREVRANK")
                        .arg(&key)
                        .arg(&filter)
                        .query_async(&mut c)
                        .await?;
                if let (Some(score), Some(rank), Some(reverse)) = (score, rank, reverse) {
                    doc.rows.push(row(filter.as_bytes().to_vec(), score));
                    doc.ranks = Some((rank + 1, reverse + 1));
                }
            }
            "hash" | "set" | "list" if mode == Exact => {
                let field = if ty == "list" {
                    filter
                        .trim()
                        .parse::<i64>()
                        .context(tr("请输入列表索引，例如 0 或 -1"))?
                        .to_string()
                } else {
                    filter.clone()
                };
                if let Some(value) = current(&mut c, &key, ty, &field).await? {
                    doc.rows.push(row(field.into_bytes(), value));
                }
            }
            "string" => {
                let mut data: Vec<u8> = cmd("GETRANGE")
                    .arg(&key)
                    .arg(0)
                    .arg(PREVIEW)
                    .query_async(&mut c)
                    .await?;
                doc.truncated = data.len() > PREVIEW;
                data.truncate(PREVIEW);
                doc.rows.push(row(vec![], data));
            }
            "json" => {
                let data = current(&mut c, &key, "json", &filter)
                    .await?
                    .context(tr("路径不存在"))?;
                doc.rows.push(row(filter.as_bytes().to_vec(), data));
            }
            "hash" | "set" => {
                let pat = if mode == ByValue || filter.is_empty() {
                    "*"
                } else {
                    &filter
                };
                let mut start = cursor;
                // A sparse value search can skip empty batches, but remains bounded
                // and cancellable. SCAN cursors must never be treated as offsets.
                for batch in 0..8 {
                    let (verb, length) = if ty == "hash" {
                        ("HSCAN", "HLEN")
                    } else {
                        ("SSCAN", "SCARD")
                    };
                    let mut q = cmd(verb);
                    q.arg(&key)
                        .arg(start)
                        .arg("MATCH")
                        .arg(pat)
                        .arg("COUNT")
                        .arg(PAGE);
                    let (n, items): (u64, Vec<Vec<u8>>) =
                        collection_page(&mut c, q, &key, length, &mut doc.total, batch == 0)
                            .await?;
                    next = (n != 0).then_some(n);
                    if ty == "hash" {
                        let mut items = items.into_iter();
                        while let (Some(field), Some(value)) = (items.next(), items.next()) {
                            if mode != ByValue || contains_text(&value, &filter) {
                                doc.rows.push(row(field, value));
                            }
                        }
                    } else {
                        doc.rows
                            .extend(items.into_iter().map(|v| row(v.clone(), v)));
                    }
                    if n == 0 || !doc.rows.is_empty() || mode != ByValue {
                        break;
                    }
                    start = n;
                }
            }
            "list" | "zset" => {
                let mut start = cursor;
                for batch in 0..8 {
                    let verb = match (ty, mode) {
                        ("list", _) => "LRANGE",
                        (_, Descending) => "ZREVRANGE",
                        _ => "ZRANGE",
                    };
                    let mut q = cmd(verb);
                    q.arg(&key).arg(start).arg(start.saturating_add(PAGE));
                    if ty == "zset" {
                        q.arg("WITHSCORES");
                    }
                    let length = if ty == "list" { "LLEN" } else { "ZCARD" };
                    let items: Vec<Vec<u8>> =
                        collection_page(&mut c, q, &key, length, &mut doc.total, batch == 0)
                            .await?;
                    let width = if ty == "list" { 1 } else { 2 };
                    next =
                        (items.len() > width * PAGE as usize).then_some(start.saturating_add(PAGE));
                    let mut items = items.into_iter();
                    for i in 0..PAGE {
                        let Some(first) = items.next() else { break };
                        if ty == "list" {
                            if mode != ByValue || contains_text(&first, &filter) {
                                doc.rows
                                    .push(row((start + i).to_string().into_bytes(), first));
                            }
                        } else {
                            doc.rows
                                .push(row(first, items.next().context(tr("缺少分数"))?));
                        }
                    }
                    if !doc.rows.is_empty() || mode != ByValue {
                        break;
                    }
                    let Some(n) = next else { break };
                    start = n;
                }
            }
            "stream" => {
                let mut bounds = filter.split_whitespace();
                let start = bounds.next().unwrap_or("-");
                let end = bounds.next().unwrap_or("+");
                ensure!(
                    bounds.next().is_none(),
                    tr("请输入起始 ID 和可选的结束 ID，以空格分隔")
                );
                let list: Vec<Value> = cmd("XRANGE")
                    .arg(&key)
                    .arg(start)
                    .arg(end)
                    .arg("COUNT")
                    .arg(PAGE + 1)
                    .query_async(&mut c)
                    .await?;
                for msg in list.iter().take(PAGE as usize) {
                    let pairs = array(at(msg, 1)?)?
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|pair| [display(&pair[0]), display(&pair[1])])
                        .collect::<Vec<_>>();
                    doc.rows
                        .push(row(bytes(at(msg, 0)?)?, serde_json::to_vec_pretty(&pairs)?));
                }
                if let Some(last) = list.get(PAGE as usize) {
                    let id = display(at(last, 0)?);
                    doc.next_stream_id = Some(if end == "+" {
                        id
                    } else {
                        format!("{id} {end}")
                    });
                    next = Some(cursor + PAGE);
                }
                match stream_groups(&mut c, &key).await {
                    Ok(groups) => doc.groups = groups.iter().map(GroupInfo::summary).collect(),
                    Err(e) => doc
                        .groups
                        .push(tf!("消费组不可用 · {e}", "Group unavailable · {e}")),
                }
            }
            other => bail!(tf!("暂不支持 {other} 类型", "Unsupported type: {other}")),
        }
        doc.key = key;
        doc.next = next;
        let length = match doc.kind.as_str() {
            "hash" => "HLEN",
            "set" => "SCARD",
            "list" => "LLEN",
            "zset" => "ZCARD",
            "stream" => "XLEN",
            _ => return Ok(doc),
        };
        // Don't require a length command when ACLs allow only the page query.
        doc.total = if cursor == 0 && filter.is_empty() && next.is_none() && mode == Browse {
            Some(doc.rows.len() as u64)
        } else if matches!(ty, "hash" | "list" | "set" | "zset") && mode != Exact {
            doc.total
        } else {
            cmd(length)
                .arg(&doc.key)
                .query_async::<u64>(&mut c)
                .await
                .ok()
        };
        Ok(doc)
    }

    pub async fn save(&mut self, m: &Change) -> Result<Saved> {
        self.write_change(m, None).await
    }
    pub async fn tracked_save(&mut self, m: &Change, trace: &mut WriteTrace) -> Result<Saved> {
        *trace = WriteTrace::default();
        self.write_change(m, Some(trace)).await
    }
    async fn write_change(&mut self, m: &Change, trace: Option<&mut WriteTrace>) -> Result<Saved> {
        if let Action::PatchHash(rows) = &m.action {
            ensure!(
                m.kind == "hash" && m.ttl.is_none(),
                tr("表格仅可修改 Hash 字段")
            );
            validate_patch(rows)?;
        }
        if let Action::CreateRows(rows) | Action::AppendRows(rows, _) = &m.action {
            validate_rows(&m.kind, rows)?;
        }
        if let Action::AppendRows(_, position) = &m.action {
            ensure!(
                *position != InsertAt::Head || m.kind == "list",
                tr("只有 List 可以头部插入")
            );
            ensure!(m.ttl.is_none(), tr("追加元素不能修改 Key 的 TTL"));
        }
        // WATCH is connection-local. Never share this connection with browsing or console requests.
        let addr = self.address(&m.key)?;
        let mut node = dial(&addr, &self.p, &self.s, false).await?;
        self.save_inner(m, &mut node.conn, trace).await
    }
    pub(super) async fn save_on(&self, m: &Change, c: &mut Conn) -> Result<Saved> {
        self.save_inner(m, c, None).await
    }
    async fn save_inner(
        &self,
        m: &Change,
        c: &mut Conn,
        mut trace: Option<&mut WriteTrace>,
    ) -> Result<Saved> {
        let key = &m.key;
        let caps = self.capabilities(key)?;
        cmd("WATCH").arg(key).query_async::<()>(c).await?;
        let ty = kind(&cmd("TYPE").arg(key).query_async::<String>(c).await?);
        let create = m.action.is_create();
        if create {
            ensure!(ty == "none", tr("目标 Key 已存在，未覆盖"))
        } else if ty == "none" {
            return Ok(Saved::Missing);
        } else if ty != m.kind
            && !(m.kind.is_empty()
                && matches!(
                    m.action,
                    Action::Delete
                        | Action::RenameKey(_)
                        | Action::CloneKey(_)
                        | Action::CopyToDb(..)
                        | Action::Expire(_)
                ))
        {
            return Ok(Saved::Conflict(tf!(
                "类型已变为 {ty}",
                "Type changed to {ty}"
            )));
        }
        if let Action::AppendRows(rows, _) = &m.action {
            let conflicts = occupied(c, key, &ty, rows).await?;
            if !conflicts.is_empty() {
                return Ok(Saved::Occupied(conflicts));
            }
        }
        if matches!(
            m.action,
            Action::Update | Action::Remove | Action::Rename(_)
        ) {
            let original = m
                .original
                .as_deref()
                .context(tr("缺少编辑原值，请重新读取"))?;
            ensure!(original.len() <= PREVIEW, tr("部分预览不可保存"));
            let latest = current(c, key, &m.kind, &m.field).await?;
            if latest.as_deref() != Some(original.as_bytes()) {
                // Only an exact editable value can become a new comparison
                // baseline. Never substitute a diagnostic or lossy UTF-8.
                return Ok(match latest {
                    None => Saved::Conflict(tr("成员或路径已删除").into()),
                    Some(v) if v.len() > PREVIEW => {
                        Saved::Conflict(tr("最新值超过预览上限").into())
                    }
                    Some(v) => match String::from_utf8(v) {
                        Ok(s) if !s.contains(['\0', '\r']) => Saved::Changed(s),
                        _ => Saved::Conflict(tr("最新值为二进制内容").into()),
                    },
                });
            }
        }
        if m.action == Action::Append && matches!(ty.as_str(), "hash" | "zset" | "set") {
            ensure!(
                current(c, key, &ty, &m.field).await?.is_none(),
                tr("该成员已存在，请选中后修改")
            );
        }
        let mut pipe = redis::pipe();
        pipe.atomic();
        let f = &m.field;
        let t = &m.text;
        match m.action {
            Action::PatchHash(ref rows) => {
                let conflicts = queue_hash_patch(caps, c, &mut pipe, key, rows).await?;
                if !conflicts.is_empty() {
                    return Ok(Saved::HashConflicts(conflicts));
                }
            }
            Action::CreateRows(ref rows) => {
                queue_rows(&mut pipe, key, &m.kind, rows, InsertAt::Tail)?
            }
            Action::AppendRows(ref rows, position) => {
                queue_rows(&mut pipe, key, &m.kind, rows, position)?
            }
            Action::Rename(ref name) => {
                ensure!(
                    ty == "zset" && !name.is_empty() && name != f,
                    tr("请填写新的成员名")
                );
                ensure!(
                    current(c, key, "zset", name).await?.is_none(),
                    tr("同名成员已存在，操作已取消")
                );
                pipe.cmd("ZADD").arg(key).arg("NX").arg(score(t)?).arg(name);
                pipe.cmd("ZREM").arg(key).arg(f);
            }
            Action::CopyToDb(ref target, db) => {
                ensure!(self.p.mode != Mode::Cluster, tr("Cluster 仅支持 DB 0"));
                ensure!(
                    db != self.p.db && db <= i32::MAX as u32,
                    tr("请指定另一个有效 DB")
                );
                // COPY keeps the absolute expiry and never changes the selected DB.
                // Without REPLACE a concurrent destination write wins.
                queue_copy(&mut pipe, caps, key, target, Some(db))?;
            }
            Action::RenameKey(ref target) | Action::CloneKey(ref target) => {
                ensure!(
                    !target.is_empty() && target.as_bytes() != key,
                    tr("请输入不同的目标 Key 名称")
                );
                ensure!(
                    self.p.mode != Mode::Cluster
                        || Slot::for_key(key) == Slot::for_key(target.as_bytes()),
                    tf!(
                        "集群模式要求源 Key 与目标 Key 在同一哈希槽，可使用相同的 {{tag}}",
                        "Cluster requires both keys in one slot. Use the same {{tag}}."
                    )
                );
                if matches!(m.action, Action::RenameKey(_)) {
                    pipe.cmd("RENAMENX").arg(key).arg(target);
                } else {
                    queue_copy(&mut pipe, caps, key, target.as_bytes(), None)?;
                }
            }
            Action::Expire(ref expiry) => {
                match expiry {
                    Expiry::At(timestamp) => {
                        // Check against Redis time as well: a past EXPIREAT would delete the key.
                        let (now, _): (i64, i64) = cmd("TIME").query_async(c).await?;
                        ensure!(
                            (1..=i32::MAX as i64).contains(&timestamp.saturating_sub(now)),
                            tr("目标时间须晚于 Redis 服务器当前时间，请核对时钟")
                        );
                        pipe.cmd("EXPIREAT").arg(key).arg(timestamp);
                    }
                    Expiry::Persist => {
                        pipe.cmd("PERSIST").arg(key);
                    }
                    Expiry::After(seconds) | Expiry::Extend(seconds) => {
                        ensure!(
                            (1..=i32::MAX as u64).contains(seconds),
                            tr("TTL 应为 1 到 2147483647 秒")
                        );
                        let base = if matches!(expiry, Expiry::Extend(_)) {
                            let left = cmd("PTTL").arg(key).query_async::<i64>(c).await?;
                            if left == -2 {
                                return Ok(Saved::Missing);
                            }
                            ensure!(left >= 0, tr("永久 Key 无需延长，请设置新的过期时间"));
                            left
                        } else {
                            0
                        };
                        let ms = base
                            .checked_add((*seconds as i64) * 1000)
                            .context(tr("过期时间过长"))?;
                        pipe.cmd("PEXPIRE").arg(key).arg(ms);
                    }
                }
                pipe.cmd("PTTL").arg(key);
            }
            Action::Delete => {
                pipe.cmd("DEL").arg(key);
            }
            Action::Remove => {
                let verb = match ty.as_str() {
                    "hash" => "HDEL",
                    "zset" => "ZREM",
                    "set" => "SREM",
                    _ => bail!(tr("不支持删除此项")),
                };
                pipe.cmd(verb).arg(key).arg(f);
                // Redis removes the key together with its last member.
                // Observe that in the same EXEC, before any concurrent recreation.
                pipe.cmd("TYPE").arg(key);
            }
            Action::GroupAdd | Action::GroupDelete => {
                ensure!(ty == "stream" && !f.is_empty(), tr("请填写消费组名称"));
                if m.action == Action::GroupAdd {
                    pipe.cmd("XGROUP").arg("CREATE").arg(key).arg(f).arg("$");
                } else {
                    pipe.cmd("XGROUP").arg("DESTROY").arg(key).arg(f);
                }
            }
            _ => match m.kind.as_str() {
                "string" => {
                    if create {
                        pipe.cmd("SET").arg(key).arg(t).arg("NX");
                    } else if caps.at_least(6, 0) == Some(false) {
                        ensure!(
                            caps.eval != Some(false),
                            tf!(
                                "Redis 5 保留 TTL 需要 EVAL，未修改数据",
                                "Keeping TTL on Redis 5 requires EVAL. No changes made."
                            )
                        );
                        pipe.cmd("EVAL").arg(UPDATE_STRING_5).arg(1).arg(key).arg(t);
                    } else {
                        pipe.cmd("SET").arg(key).arg(t).arg("XX").arg("KEEPTTL");
                    }
                }
                "json" => {
                    ensure!(
                        caps.json_set != Some(false),
                        tf!(
                            "服务器未提供 JSON.SET，请检查 JSON 模块",
                            "JSON.SET unavailable. Check the JSON module."
                        )
                    );
                    let _: serde_json::Value = serde_json::from_str(t)?;
                    let path = json_path(f);
                    ensure!(
                        !path.contains(['*', '?', '@', ',', ':', '$'])
                            && !path.contains("..")
                            && path.starts_with('.'),
                        tr("保存请使用单一路径，例如 .user.name")
                    );
                    pipe.cmd("JSON.SET").arg(key).arg(path).arg(t);
                }
                "hash" => {
                    if !create
                        && m.action == Action::Update
                        && preserve_fields(c, caps, key, &[f.as_str()]).await?
                    {
                        pipe.cmd("HSETEX")
                            .arg(key)
                            .arg("FXX")
                            .arg("KEEPTTL")
                            .arg("FIELDS")
                            .arg(1)
                            .arg(f)
                            .arg(t);
                    } else {
                        pipe.cmd("HSET").arg(key).arg(f).arg(t);
                    }
                }
                "list" => {
                    if m.action == Action::Update {
                        pipe.cmd("LSET").arg(key).arg(f).arg(t);
                    } else {
                        pipe.cmd(if f == "head" { "LPUSH" } else { "RPUSH" })
                            .arg(key)
                            .arg(t);
                    }
                }
                "set" => {
                    pipe.cmd("SADD").arg(key).arg(f);
                }
                "zset" => {
                    pipe.cmd("ZADD").arg(key).arg(score(t)?).arg(f);
                }
                "stream" => queue_message(&mut pipe, key, t)?,
                _ => bail!(tr("不支持的类型")),
            },
        }
        if let Some(seconds) = m.ttl {
            ensure!(
                seconds > 0 && seconds <= i32::MAX as u64,
                tr("TTL 应为正整数秒，留空表示永久")
            );
            if create {
                pipe.cmd("EXPIRE").arg(key).arg(seconds);
            }
        }
        if let Some(t) = trace.as_deref_mut() {
            if caps.pexpiretime.or_else(|| caps.at_least(7, 0)) == Some(false) {
                t.reason = tr("服务器不支持 PEXPIRETIME（Redis 7.0+），仅记录摘要");
            } else {
                t.capture(c, m, &ty, self.p.db).await;
            }
            if t.snapshot.is_some() {
                pipe.cmd("DUMP").arg(key).cmd("PEXPIRETIME").arg(key);
            }
            t.submitted = true;
        }
        let reply: Option<Vec<Value>> =
            pipe.query_async(c)
                .await
                .context(crate::recovery::UnknownOutcome(
                    "提交失败或结果未知，请刷新核对后再操作",
                ))?;
        let Some(mut reply) = reply else {
            return Ok(Saved::Conflict(
                tr("提交期间内容再次变化，请刷新核对").into(),
            ));
        };
        if let Some(t) = trace {
            t.complete(&mut reply);
        }
        if m.kind == "string"
            && m.action == Action::Update
            && matches!(reply.first(), Some(Value::Nil))
        {
            return Ok(Saved::Missing);
        }
        if matches!(m.action, Action::CopyToDb(..) | Action::CloneKey(_))
            && matches!(reply.first(), Some(Value::Int(-1)))
        {
            return Ok(Saved::Missing);
        }
        if m.action == Action::Remove {
            ensure!(
                matches!(reply.first(), Some(Value::Int(1))),
                tr("成员已不存在，未删除")
            );
            if reply.get(1).is_some_and(|v| display(v) == "none") {
                return Ok(Saved::Emptied);
            }
        }
        if m.action == Action::GroupDelete {
            ensure!(
                matches!(reply.first(), Some(Value::Int(1))),
                tr("消费组不存在，未删除")
            );
        }
        if matches!(m.action, Action::CopyToDb(..)) {
            return match reply.first() {
                Some(Value::Int(1)) => Ok(Saved::Done),
                Some(Value::Int(0)) => Ok(Saved::Conflict(tr("目标 Key 已存在，未覆盖").into())),
                _ => bail!(tr("未取得复制结果，请核对目标 DB")),
            };
        }
        if matches!(m.action, Action::RenameKey(_) | Action::CloneKey(_)) {
            ensure!(
                matches!(reply.first(), Some(Value::Int(1))),
                tr("目标 Key 已存在，未覆盖")
            );
        }
        if matches!(m.action, Action::Expire(_)) {
            let Some(Value::Int(ms)) = reply.last() else {
                bail!(tr("未取得修改后的 TTL，请刷新核对"))
            };
            return Ok(if *ms == -2 {
                Saved::Missing
            } else {
                Saved::Ttl(*ms)
            });
        }
        if let Action::AppendRows(rows, position) = &m.action {
            return Ok(Saved::Added(Added::from_reply(
                &ty, rows, *position, &reply,
            )));
        }
        Ok(Saved::Done)
    }
}

#[cfg(test)]
mod draft_row_tests {
    use super::{DraftRow, validate_rows};

    #[test]
    fn binary_previews_remain_byte_exact_and_bounded() {
        assert_eq!(super::hex(&[]), "");
        assert_eq!(super::hex(&[0, 9, 10, 127, 255]), "00 09 0a 7f ff");
        let item = super::row(vec![0xff], vec![0xff; super::PREVIEW * 2]);
        assert!(item.binary && item.text.ends_with("ff …"));
        assert_eq!(item.raw.unwrap().len(), super::PREVIEW + 1);
        let item = super::row("字段".as_bytes().to_vec(), "中文".as_bytes().to_vec());
        assert_eq!(item.field, "字段");
        assert_eq!(item.text, "中文");
        assert!(!item.binary && item.raw.is_none());
    }

    fn row(field: &str, text: &str) -> DraftRow {
        DraftRow {
            field: field.to_owned(),
            text: text.to_owned(),
        }
    }

    #[test]
    fn rejects_duplicate_fields_or_members_but_preserves_repeated_elements() {
        let rows = [row("a", "1"), row("b", "2"), row("a", "1")];
        for kind in ["hash", "set", "zset"] {
            let error = validate_rows(kind, &rows).unwrap_err().to_string();
            assert!(error.contains("第 3 行") && error.contains("第 1 行"));
            assert!(validate_rows(kind, &[row("", "1")]).is_err());
        }
        assert!(validate_rows("hash", &[row("空值", "")]).is_ok());
        assert!(validate_rows("list", &[row("", "a"), row("", "a")]).is_ok());
    }

    #[test]
    fn checks_all_rows_before_submission() {
        for kind in ["hash", "set", "list", "zset", "stream"] {
            assert!(validate_rows(kind, &[]).is_err());
        }
        for invalid in ["", "NaN", "inf", "1e500", "abc", "1e-999", "-0.000001E-900"] {
            assert!(validate_rows("zset", &[row("A", "-5.25"), row("B", invalid)]).is_err());
        }
        for valid in ["0", "-0", "0.0e-999", "+1e3", "1.23e-120", "5e-324"] {
            assert!(validate_rows("zset", &[row("a", valid)]).is_ok(), "{valid}");
        }
        for invalid in ["", "[]", "{}", r#"[["id",4]]"#, r#"[["id"]]"#] {
            let bad = [row("", r#"[["id","1"]]"#), row("", invalid)];
            assert!(
                validate_rows("stream", &bad)
                    .unwrap_err()
                    .to_string()
                    .contains("第 2 行")
            );
        }
        assert!(validate_rows("string", &[row("", "a")]).is_err());
    }
}
