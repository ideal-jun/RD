//! Short-lived, non-serializable before/after images. The before image belongs
//! to the WATCH on the writer, the after image comes from that same EXEC.
use super::*;
use desk_core::i18n::tr;
use std::time::Instant;
const LIMIT: usize = 1024 * 1024;

#[derive(Clone, PartialEq, Eq)]
struct Image {
    raw: Option<Vec<u8>>,
    // PEXPIRETIME: -2 missing, -1 persistent, otherwise Redis absolute time.
    expires: i64,
}
impl Image {
    fn size(&self) -> usize {
        self.raw.as_ref().map_or(0, Vec::len)
    }
    fn valid(&self) -> bool {
        // Redis Lua numbers cannot compare larger timestamps exactly.
        self.expires < (1_i64 << 53)
            && self.size() <= LIMIT
            && match self.expires {
                -2 => self.raw.is_none(),
                -1.. => self.raw.is_some(),
                _ => false,
            }
    }
    fn summary(&self) -> ImageInfo {
        ImageInfo {
            bytes: self.size(),
            expires: self.expires,
        }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct ImageInfo {
    pub bytes: usize,
    pub expires: i64,
}
pub struct Verification {
    pub previews: Option<[String; 3]>,
    pub field_check: bool,
    pub key: Vec<u8>,
    pub before: ImageInfo,
    pub expected: Option<ImageInfo>,
    pub current: ImageInfo,
    pub value_matches: Option<bool>,
    pub expiry_matches: Option<bool>,
    pub matches_before: bool,
    pub can_restore: bool,
    pub explanation: &'static str,
}
enum Intent {
    Delete,
    Set(Vec<u8>, Option<i64>),
    Hash(Vec<(String, String)>),
    Expire(Option<i64>),
    Other,
}
pub struct Snapshot {
    key: Vec<u8>,
    db: u32,
    before: Image,
    after: Option<Image>,
    intent: Intent,
    created: Instant,
    recovery: bool,
    previews: Option<[String; 2]>,
}
impl Snapshot {
    pub fn size(&self) -> usize {
        self.key.len()
            + self.before.size()
            + self.after.as_ref().map_or(0, Image::size)
            + self
                .previews
                .as_ref()
                .map_or(0, |p| p.iter().map(String::len).sum())
            + match &self.intent {
                Intent::Set(text, _) => text.len(),
                Intent::Hash(rows) => rows.iter().map(|(k, v)| k.len() + v.len() + 64).sum(),
                _ => 0,
            }
    }
    pub fn images(&self) -> (ImageInfo, Option<ImageInfo>) {
        (
            self.before.summary(),
            self.after.as_ref().map(Image::summary),
        )
    }
    pub fn expired(&self) -> bool {
        self.created.elapsed() >= Duration::from_secs(1800)
    }
    pub fn remaining_secs(&self) -> u64 {
        1800u64.saturating_sub(self.created.elapsed().as_secs())
    }
    pub fn key(&self) -> &[u8] {
        &self.key
    }
    pub fn restorable(&self) -> bool {
        !self.recovery && self.after.as_ref().is_some_and(|a| a != &self.before) && !self.expired()
    }
    // A recovery is itself a write. Keep its expected state for read-only
    // reconciliation, without making the snapshot reusable as an undo chain.
    pub fn into_recovery(mut self) -> Self {
        if let Some(post) = &mut self.after {
            std::mem::swap(post, &mut self.before);
        }
        if let Some(previews) = &mut self.previews {
            previews.swap(0, 1);
        }
        self.recovery = true;
        self
    }
    fn check_db(&self, db: u32) -> Result<()> {
        ensure!(db == self.db, tr("数据库已切换，操作已取消"));
        ensure!(!self.expired(), tr("会话快照已超时"));
        Ok(())
    }
    fn verify(
        &self,
        current: Image,
        text: Option<Vec<u8>>,
        fields: Option<&Value>,
        now: i64,
    ) -> Verification {
        let original = current == self.before;
        let expired = self.before.expires >= 0 && self.before.expires <= now;
        let (value, expiry) = match (&self.after, &self.intent) {
            (Some(target), _) => (
                Some(current.raw == target.raw),
                Some(current.expires == target.expires),
            ),
            (None, Intent::Delete) => (Some(current.raw.is_none()), Some(current.expires == -2)),
            (None, Intent::Set(data, deadline)) => (
                Some(text.as_ref() == Some(data)),
                deadline.map(|d| d == current.expires),
            ),
            (None, Intent::Hash(rows)) => {
                let ok = fields.and_then(|v| array(v).ok()).is_some_and(|a| {
                    a.len() == rows.len()
                        && a.iter().zip(rows).all(|(v, (_, value))| {
                            bytes(v).is_ok_and(|got| got == value.as_bytes())
                        })
                });
                (Some(ok), Some(current.expires == self.before.expires))
            }
            (None, Intent::Expire(deadline)) => (
                Some(current.raw == self.before.raw),
                deadline.map(|d| d == current.expires),
            ),
            _ => (None, None),
        };
        let matched = value == Some(true) && expiry == Some(true);
        let can_restore = matched && self.restorable() && !expired;
        let explanation = if self.recovery {
            if matched {
                tr("当前状态与恢复目标一致。此记录仅供核对。")
            } else {
                tr("当前内容或过期时间与恢复目标不同，请检查后续写入。")
            }
        } else if self.after.is_none() {
            if matched {
                tr("当前状态符合预期，无法据此证明该次请求已执行。请勿重复写入。")
            } else if original {
                tr("仍与写入前一致，无法确认此次提交结果。")
            } else if value == Some(false) || expiry == Some(false) {
                tr("当前状态与预期不符，可能有其他写入。请核对后再处理。")
            } else {
                tr("内容或 TTL 已变化，缺少完整回执，无法判断是否由本次写入造成。")
            }
        } else if !matched {
            if original {
                tr("当前状态已是操作前的状态，无需恢复。")
            } else if current.raw.is_none() {
                tr("Key 已过期或被删除，无法覆盖当前状态。")
            } else if value == Some(false) {
                tr("内容已变化。为保护后续写入，本次不能恢复。")
            } else {
                tr("过期时间已变化。为保护后续写入，本次不能恢复。")
            }
        } else if expired {
            tr("原过期时间已到，不能恢复已过期的数据。")
        } else if original {
            tr("写入前后状态相同，无需恢复。")
        } else {
            tr("内容与过期时间均符合写入结果。恢复时会再次核对。")
        };
        Verification {
            field_check: matches!(self.intent, Intent::Hash(_)),
            previews: self.previews.as_ref().map(|[a, b]| {
                [
                    a.clone(),
                    b.clone(),
                    if current.raw.is_none() {
                        tr("(不存在)").into()
                    } else {
                        text.as_deref()
                            .map_or_else(|| tr("(类型已变化)").into(), string_preview)
                    },
                ]
            }),
            key: self.key.clone(),
            before: self.before.summary(),
            expected: self.after.as_ref().map(Image::summary),
            current: current.summary(),
            value_matches: value,
            expiry_matches: expiry,
            matches_before: original,
            can_restore,
            explanation,
        }
    }
}

fn string_preview(data: &[u8]) -> String {
    if data.is_empty() {
        return tr("(空字符串)").into();
    }
    let s = String::from_utf8_lossy(data);
    if data.contains(&0) || matches!(s, std::borrow::Cow::Owned(_)) {
        return tr("(二进制值或不完整的 UTF-8)").into();
    }
    let mut out = s.chars().take(120).collect::<String>();
    if out.len() != s.len() {
        out.push('…');
    }
    format!("{out:?}")
}
#[derive(Default)]
pub struct WriteTrace {
    pub submitted: bool,
    pub snapshot: Option<Snapshot>,
    pub reason: &'static str,
}
fn eligible(m: &Change, ty: &str) -> bool {
    let kind = if m.action.is_create() { &m.kind } else { ty };
    if !matches!(kind, "string" | "hash" | "set" | "zset" | "list" | "json") || m.key.len() > 4096 {
        return false;
    }
    !matches!(
        m.action,
        Action::RenameKey(_)
            | Action::CloneKey(_)
            | Action::CopyToDb(..)
            | Action::GroupAdd
            | Action::GroupDelete
    )
}
fn estimate(m: &Change) -> usize {
    match &m.action {
        Action::CreateRows(rows) | Action::AppendRows(rows, _) => {
            rows.iter().map(|r| r.text.len() + r.field.len() + 64).sum()
        }
        Action::PatchHash(rows) => rows
            .iter()
            .map(|r| r.value.len() + r.field.len() + 64)
            .sum(),
        _ => m.text.len() + m.field.len(),
    }
}
async fn bounded(c: &mut Conn, key: &[u8]) -> Result<bool> {
    let size: Option<u64> = cmd("MEMORY").arg("USAGE").arg(key).query_async(c).await?;
    Ok(size.unwrap_or_default() <= LIMIT as u64)
}
impl WriteTrace {
    pub(super) async fn capture(&mut self, c: &mut Conn, m: &Change, ty: &str, db: u32) {
        if !eligible(m, ty) {
            self.reason = tr("此类型或操作只记摘要");
            return;
        }
        self.reason = tr("未获取快照，请检查 Redis 版本及读取权限");
        match bounded(c, &m.key).await {
            Ok(true) => {}
            Ok(false) => {
                self.reason = tr("Key 超过快照上限");
                return;
            }
            Err(_) => return,
        }
        let Ok((raw, expires)) = redis::pipe()
            .cmd("DUMP")
            .arg(&m.key)
            .cmd("PEXPIRETIME")
            .arg(&m.key)
            .query_async::<(Option<Vec<u8>>, i64)>(c)
            .await
        else {
            return;
        };
        let before = Image { raw, expires };
        if !before.valid() || before.size().saturating_add(estimate(m)) > LIMIT {
            self.reason = tr("快照或预计写入超过 1 MiB");
            return;
        }
        if before.raw.is_none() != m.action.is_create() {
            return;
        }
        let intent = match &m.action {
            Action::Delete => Intent::Delete,
            Action::PatchHash(rows) => Intent::Hash(
                rows.iter()
                    .map(|r| (r.field.clone(), r.value.clone()))
                    .collect(),
            ),
            Action::Update | Action::Append if m.kind == "hash" => {
                Intent::Hash(vec![(m.field.clone(), m.text.clone())])
            }
            Action::AppendRows(rows, _) if m.kind == "hash" => Intent::Hash(
                rows.iter()
                    .map(|r| (r.field.clone(), r.text.clone()))
                    .collect(),
            ),
            Action::Expire(exp) => Intent::Expire(match exp {
                Expiry::At(s) => s.checked_mul(1000),
                Expiry::Persist => Some(-1),
                _ => None,
            }),
            Action::Create | Action::Update if m.kind == "string" => Intent::Set(
                m.text.as_bytes().to_vec(),
                if m.action.is_create() {
                    m.ttl.is_none().then_some(-1)
                } else {
                    Some(expires)
                },
            ),
            _ => Intent::Other,
        };
        let previews = if ty == "string" || (m.action.is_create() && m.kind == "string") {
            let old = if m.action.is_create() {
                Some(tr("(不存在)").into())
            } else if m.action == Action::Update {
                m.original.as_deref().map(|v| string_preview(v.as_bytes()))
            } else {
                cmd("GETRANGE")
                    .arg(&m.key)
                    .arg(0)
                    .arg(511)
                    .query_async::<Vec<u8>>(c)
                    .await
                    .ok()
                    .map(|data| string_preview(&data))
            };
            old.map(|a| {
                let b = match m.action {
                    Action::Delete => tr("(不存在)").into(),
                    Action::Expire(_) => a.clone(),
                    _ => string_preview(m.text.as_bytes()),
                };
                [a, b]
            })
        } else {
            None
        };
        self.snapshot = Some(Snapshot {
            recovery: false,
            previews,
            key: m.key.clone(),
            db,
            before,
            after: None,
            intent,
            created: Instant::now(),
        });
        self.reason = "";
    }
    pub(super) fn complete(&mut self, values: &mut Vec<Value>) {
        let Some(s) = self.snapshot.as_mut() else {
            return;
        };
        let ttl = values.pop();
        let raw = values.pop();
        if let (Some(Value::Int(expires)), Some(payload)) = (ttl, raw) {
            let img = Image {
                raw: if matches!(payload, Value::Nil) {
                    None
                } else {
                    bytes(&payload).ok()
                },
                expires,
            };
            if img.valid() {
                s.after = Some(img);
                s.intent = Intent::Other;
                return;
            }
        }
        self.reason = tr("写入后未取得完整快照");
        self.snapshot = None;
    }
}

// No second request between comparison and mutation. Pass only opaque binary
// arguments. The old deadline is never turned into a fresh relative TTL.
const RECOVER: &str = r#"
local k=KEYS[1]
local expiry=redis.call('PEXPIRETIME',k)
if expiry~=tonumber(ARGV[1]) then return -1 end
if expiry~=-2 then
    if redis.call('MEMORY','USAGE',k)>1048576 or redis.call('DUMP',k)~=ARGV[2] then return -1 end
end
local old=tonumber(ARGV[3])
if old==-2 then return redis.call('DEL',k) end
if old>=0 then
    local t=redis.call('TIME')
    if old<=t[1]*1000+math.floor(t[2]/1000) then return -2 end
end
if old==-1 then
    redis.call('RESTORE',k,0,ARGV[4],'REPLACE')
else
    redis.call('RESTORE',k,ARGV[3],ARGV[4],'REPLACE','ABSTTL')
end
return 1
"#;
impl Client {
    pub async fn verify_snapshot(&mut self, s: &Snapshot) -> Result<Verification> {
        s.check_db(self.p.db)?;
        let mut c = self.conn(&s.key).await?;
        ensure!(
            bounded(&mut c, &s.key).await?,
            tr("当前 Key 超过 1 MiB，已停止核对")
        );
        let mut pipe = redis::pipe();
        pipe.atomic()
            .cmd("DUMP")
            .arg(&s.key)
            .cmd("PEXPIRETIME")
            .arg(&s.key)
            .cmd("TIME");
        // Avoid WRONGTYPE on the common case of a later type change.
        let ty = cmd("TYPE")
            .arg(&s.key)
            .query_async::<String>(&mut c)
            .await?;
        if ty == "string" && (s.previews.is_some() || matches!(s.intent, Intent::Set(..))) {
            let limit = if matches!(s.intent, Intent::Set(..)) {
                LIMIT
            } else {
                511
            };
            pipe.cmd("GETRANGE").arg(&s.key).arg(0).arg(limit);
        } else if ty == "hash"
            && let Intent::Hash(rows) = &s.intent
        {
            pipe.cmd("HMGET")
                .arg(&s.key)
                .arg(rows.iter().map(|(k, _)| k).collect::<Vec<_>>());
        }
        let data: Vec<Value> = pipe.query_async(&mut c).await?;
        let raw = match at_index(&data, 0)? {
            Value::Nil => None,
            v => Some(bytes(v)?),
        };
        let expires = display(at_index(&data, 1)?).parse()?;
        let clock = at_index(&data, 2)?;
        let now = display(at(clock, 0)?).parse::<i64>()? * 1000
            + display(at(clock, 1)?).parse::<i64>()? / 1000;
        Ok(s.verify(
            Image { raw, expires },
            data.get(3).and_then(|v| bytes(v).ok()),
            data.get(3),
            now,
        ))
    }
    pub async fn restore_snapshot(&mut self, s: &Snapshot) -> Result<()> {
        s.check_db(self.p.db)?;
        ensure!(s.restorable(), tr("缺少明确的写入结果，无法恢复"));
        let post = s.after.as_ref().context(tr("缺少写入后快照"))?;
        let mut c = self.conn(&s.key).await?;
        let n = cmd("EVAL")
            .arg(RECOVER)
            .arg(1)
            .arg(&s.key)
            .arg(post.expires)
            .arg(post.raw.as_deref().unwrap_or_default())
            .arg(s.before.expires)
            .arg(s.before.raw.as_deref().unwrap_or_default())
            .query_async::<i64>(&mut c)
            .await
            .context(tr("恢复未获确认，请核对当前状态和脚本权限"))?;
        match n {
            1 => Ok(()),
            -2 => bail!(tr("原过期时间已到，未执行恢复")),
            _ => bail!(tr("内容或 TTL 已变化，未执行恢复，请重新核对")),
        }
    }
}
fn at_index(values: &[Value], i: usize) -> Result<&Value> {
    values.get(i).context(tr("缺少核对结果"))
}
#[derive(Debug)]
pub(crate) struct UnknownOutcome(pub(crate) &'static str);
impl std::fmt::Display for UnknownOutcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(tr(self.0))
    }
}
impl std::error::Error for UnknownOutcome {}

pub fn uncertain(e: &anyhow::Error) -> bool {
    e.downcast_ref::<redis::RedisError>()
        .is_some_and(|r| r.is_timeout() || r.is_io_error())
        || e.downcast_ref::<tokio::time::error::Elapsed>().is_some()
        || e.is::<UnknownOutcome>()
}

#[cfg(test)]
mod tests {
    #[test]
    fn outcome_is_independent_of_display_text() {
        let err = anyhow::anyhow!("failure").context(UnknownOutcome("test"));
        assert!(uncertain(&err));
        assert!(!uncertain(&anyhow::anyhow!("结果未知")));
    }
    use super::*;
    #[test]
    fn expired_session_snapshot_cannot_be_checked_or_reused() {
        let mut s = Snapshot {
            key: b"one".to_vec(),
            db: 1,
            before: Image {
                raw: Some(vec![1]),
                expires: -1,
            },
            after: Some(Image {
                raw: None,
                expires: -2,
            }),
            intent: Intent::Other,
            created: Instant::now(),
            recovery: false,
            previews: None,
        };
        assert!(s.check_db(1).is_ok() && s.restorable());
        assert!(s.check_db(2).is_err());
        s.created -= Duration::from_secs(1801);
        assert!(s.expired() && !s.restorable());
        assert_eq!(s.remaining_secs(), 0);
        assert!(s.check_db(1).is_err());
    }
}
