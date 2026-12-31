//! Read-only group inspection never uses XREADGROUP or changes the PEL.
use super::*;
use desk_core::i18n::tr;
use desk_core::tf;

pub const PENDING_PAGE: usize = 50;
#[derive(Default, Clone, PartialEq, Eq)]
pub struct StreamQuery {
    pub key: Vec<u8>,
    pub group: Option<Vec<u8>>,
    pub consumer: Option<Vec<u8>>,
    /// First unseen message (inclusive), including on pre-6.2 servers.
    pub start: Option<String>,
}
pub struct GroupInfo {
    pub name: Vec<u8>,
    pub consumers: u64,
    pub pending: u64,
    pub last_id: String,
    pub lag: Option<u64>,
}
impl GroupInfo {
    pub fn summary(&self) -> String {
        tf!(
            "{} · {} 位消费者 · {} 条待确认",
            "{} · {} consumers · {} pending",
            String::from_utf8_lossy(&self.name),
            self.consumers,
            self.pending
        )
    }
}
pub struct ConsumerInfo {
    pub name: Vec<u8>,
    pub pending: u64,
    pub idle_ms: u64,
    pub inactive_ms: Option<u64>,
}
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct PendingEntry {
    pub id: String,
    pub owner: Vec<u8>,
    pub idle_ms: u64,
    pub deliveries: u64,
}
pub struct StreamPage {
    pub query: StreamQuery,
    pub groups: Vec<GroupInfo>,
    pub consumers: Vec<ConsumerInfo>,
    pub entries: Vec<PendingEntry>,
    pub next: Option<String>,
}
impl StreamPage {
    pub fn selected(&self) -> Option<&GroupInfo> {
        let name = self.query.group.as_ref()?;
        self.groups.iter().find(|g| &g.name == name)
    }
}
#[derive(Clone)]
pub enum Settlement {
    Ack,
    Claim { target: String, min_idle_ms: u64 },
}
#[derive(Clone)]
pub struct StreamChange {
    pub db: u32,
    pub key: Vec<u8>,
    pub group: Vec<u8>,
    pub entries: Vec<PendingEntry>,
    pub action: Settlement,
}
impl StreamChange {
    pub fn validate(&self) -> Result<()> {
        ensure!(
            (1..=PENDING_PAGE).contains(&self.entries.len()),
            tr("请选择本页的待确认消息")
        );
        let mut ids = std::collections::HashSet::new();
        for row in &self.entries {
            ensure!(
                ids.insert(&row.id) && valid_id(&row.id),
                tr("消息 ID 重复或格式无效")
            );
            if let Settlement::Claim {
                target,
                min_idle_ms,
            } = &self.action
            {
                ensure!(
                    !target.trim().is_empty()
                        && target.len() <= 1024
                        && !target.chars().any(char::is_control),
                    tr("请填写有效的目标消费者")
                );
                ensure!(
                    row.owner != target.as_bytes(),
                    tf!(
                        "{} 已属于目标消费者",
                        "{} already assigned to target",
                        row.id
                    )
                );
                ensure!(*min_idle_ms <= i64::MAX as u64, tr("最小空闲时间过大"));
            }
        }
        Ok(())
    }
}
fn valid_id(s: &str) -> bool {
    s.split_once('-')
        .is_some_and(|(a, b)| a.parse::<u64>().is_ok() && b.parse::<u64>().is_ok())
}
type Info = HashMap<String, Value>;
fn field<'a>(row: &'a Info, name: &str) -> Result<&'a Value> {
    row.get(name)
        .with_context(|| tf!("XINFO 缺少 {name}", "XINFO missing {name}"))
}
fn number(row: &Info, name: &str) -> Result<u64> {
    Ok(display(field(row, name)?).parse()?)
}
fn parse_group(row: Info) -> Result<GroupInfo> {
    Ok(GroupInfo {
        name: bytes(field(&row, "name")?)?,
        consumers: number(&row, "consumers")?,
        pending: number(&row, "pending")?,
        last_id: display(field(&row, "last-delivered-id")?),
        lag: number(&row, "lag").ok(),
    })
}
fn parse_consumer(row: Info) -> Result<ConsumerInfo> {
    Ok(ConsumerInfo {
        name: bytes(field(&row, "name")?)?,
        pending: number(&row, "pending")?,
        idle_ms: number(&row, "idle")?,
        inactive_ms: number(&row, "inactive").ok(),
    })
}

// Check ownership, delivery count and idle time in the same atomic operation
// as the single mutation. Never ACK a message reclaimed after the preview.
// All user data is passed as binary-safe arguments, never as Lua source.
const SETTLE: &str = r#"
local group, action, target, minimum = ARGV[1], ARGV[2], ARGV[3], ARGV[4]
local ids = {}
for i=5,#ARGV,4 do
    local id = ARGV[i]
    local p = redis.call('XPENDING', KEYS[1], group, id, id, 1)[1]
    if not p or p[2] ~= ARGV[i+1] or p[4] ~= tonumber(ARGV[i+2]) or p[3] < tonumber(ARGV[i+3]) then
        return -1
    end
    if action == 'claim' and p[3] < tonumber(minimum) then return -2 end
    table.insert(ids, id)
end
if action == 'ack' then
    return redis.call('XACK', KEYS[1], group, unpack(ids))
end
table.insert(ids, 'JUSTID')
return #redis.call('XCLAIM', KEYS[1], group, target, minimum, unpack(ids))
"#;

pub(super) async fn stream_groups(c: &mut Conn, key: &[u8]) -> Result<Vec<GroupInfo>> {
    cmd("XINFO")
        .arg("GROUPS")
        .arg(key)
        .query_async::<Vec<Info>>(c)
        .await?
        .into_iter()
        .map(parse_group)
        .collect()
}
impl Client {
    pub async fn stream_page(&mut self, mut query: StreamQuery) -> Result<StreamPage> {
        let mut c = self.conn(&query.key).await?;
        let groups = stream_groups(&mut c, &query.key).await?;
        if let Some(wanted) = &query.group {
            ensure!(
                groups.iter().any(|g| &g.name == wanted),
                tr("消费组已不存在，请重新打开 Stream")
            );
        } else {
            // Prioritize work that can actually be inspected on first open.
            query.group = groups
                .iter()
                .rev()
                .max_by_key(|g| (g.pending, g.lag.unwrap_or(0)))
                .map(|g| g.name.clone());
            query.consumer = None;
            query.start = None;
        }
        let mut page = StreamPage {
            query,
            groups,
            consumers: vec![],
            entries: vec![],
            next: None,
        };
        let q = &page.query;
        let Some(group) = &q.group else {
            return Ok(page);
        };
        page.consumers = cmd("XINFO")
            .arg("CONSUMERS")
            .arg(&q.key)
            .arg(group)
            .query_async::<Vec<Info>>(&mut c)
            .await?
            .into_iter()
            .map(parse_consumer)
            .collect::<Result<_>>()?;
        if let Some(name) = &q.consumer {
            ensure!(
                page.consumers.iter().any(|c| &c.name == name),
                tr("消费者已不存在，请重新打开 Stream")
            );
        }
        let mut pending = cmd("XPENDING");
        pending
            .arg(&q.key)
            .arg(group)
            .arg(q.start.as_deref().unwrap_or("-"))
            .arg("+")
            .arg(PENDING_PAGE + 1);
        if let Some(name) = &q.consumer {
            pending.arg(name);
        }
        let rows: Vec<(String, Vec<u8>, u64, u64)> = pending.query_async(&mut c).await?;
        for (id, owner, idle_ms, deliveries) in rows {
            if page.entries.len() == PENDING_PAGE {
                page.next = Some(id);
                break;
            }
            page.entries.push(PendingEntry {
                id,
                owner,
                idle_ms,
                deliveries,
            });
        }
        Ok(page)
    }
    pub async fn stream_entry(&mut self, key: &[u8], id: &str) -> Result<String> {
        ensure!(valid_id(id), tr("无效的消息 ID"));
        let mut c = self.conn(key).await?;
        let rows: Vec<Value> = cmd("XRANGE")
            .arg(key)
            .arg(id)
            .arg(id)
            .arg("COUNT")
            .arg(1)
            .query_async(&mut c)
            .await?;
        let r = rows
            .first()
            .context(tr("原消息已删除或已被裁剪，仅保留待确认记录"))?;
        let pairs = array(at(r, 1)?)?
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| [display(&p[0]), display(&p[1])])
            .collect::<Vec<_>>();
        let body = serde_json::to_string_pretty(&pairs)?;
        ensure!(
            body.len() <= 512 * 1024,
            tr("消息超过 512 KiB，无法在此预览")
        );
        Ok(body)
    }
    pub async fn settle(&mut self, change: &StreamChange) -> Result<usize> {
        change.validate()?;
        ensure!(change.db == self.p.db, tr("数据库已切换，请刷新"));
        let mut conn = self.conn(&change.key).await?;
        let mut op = cmd("EVAL");
        op.arg(SETTLE).arg(1).arg(&change.key).arg(&change.group);
        match &change.action {
            Settlement::Ack => op.arg("ack").arg("").arg(0),
            Settlement::Claim {
                target,
                min_idle_ms,
            } => op.arg("claim").arg(target).arg(*min_idle_ms),
        };
        for row in &change.entries {
            op.arg(&row.id)
                .arg(&row.owner)
                .arg(row.deliveries)
                .arg(row.idle_ms);
        }
        let n: i64 = op
            .query_async(&mut conn)
            .await
            .context(tr("操作未获确认，请刷新核对，执行需要 EVAL 权限"))?;
        match n {
            -1 => bail!(tr("消息已处理或归属已变化，整批未执行，请刷新")),
            -2 => bail!(tr("有消息尚未达到最小空闲时间，整批未执行")),
            _ => Ok(usize::try_from(n)?),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn absent_lag_is_not_zero() {
        let mut row = Info::from([
            ("name".into(), Value::BulkString(b"orders".to_vec())),
            ("consumers".into(), Value::Int(1)),
            ("pending".into(), Value::Int(3)),
            (
                "last-delivered-id".into(),
                Value::BulkString(b"10-0".to_vec()),
            ),
        ]);
        assert!(parse_group(row.clone()).unwrap().lag.is_none());
        row.insert("lag".into(), Value::Nil);
        assert!(parse_group(row.clone()).unwrap().lag.is_none());
        row.insert("lag".into(), Value::Int(0));
        assert_eq!(parse_group(row).unwrap().lag, Some(0));
    }
}
