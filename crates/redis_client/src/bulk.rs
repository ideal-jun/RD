//! A batch is a frozen list of binary key names, never a pattern evaluated during a write.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use desk_core::Risk;
use desk_core::i18n::tr;
use desk_core::tf;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Default, PartialEq, Eq)]
pub enum ExpirationFilter {
    #[default]
    Any,
    Permanent,
    Timed {
        min: Option<u64>,
        max: Option<u64>,
    },
}

#[derive(Clone, Default, PartialEq, Eq)]
pub struct KeyFilter {
    pub kinds: Vec<String>,
    pub expiration: ExpirationFilter,
}
impl KeyFilter {
    pub fn accepts(&self, kind: &str, ttl: Option<i64>) -> bool {
        if kind == "none" || (!self.kinds.is_empty() && !self.kinds.iter().any(|k| k == kind)) {
            return false;
        }
        match self.expiration {
            ExpirationFilter::Any => true,
            ExpirationFilter::Permanent => ttl == Some(-1),
            ExpirationFilter::Timed { min, max } => ttl
                .and_then(|s| u64::try_from(s).ok())
                .is_some_and(|s| min.is_none_or(|x| s >= x) && max.is_none_or(|x| s <= x)),
        }
    }
}

const FORMAT: &str = "redis-desk/v1";
const LIMIT: usize = 64 * 1024 * 1024;
const MAX_KEYS: usize = 100_000;
fn now_ms() -> Result<u64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)?
        .as_millis()
        .try_into()?)
}
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum Name {
    Text(String),
    Binary { base64: String },
}
impl Name {
    fn encode(key: &[u8]) -> Self {
        match std::str::from_utf8(key) {
            Ok(s) => Self::Text(s.to_owned()),
            Err(_) => Self::Binary {
                base64: STANDARD.encode(key),
            },
        }
    }
    fn bytes(&self) -> Result<Vec<u8>> {
        match self {
            Self::Text(s) => Ok(s.as_bytes().to_vec()),
            Self::Binary { base64 } => Ok(STANDARD.decode(base64)?),
        }
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    key: Name,
    kind: String,
    // Null explicitly denotes a permanent key. A missing field indicates
    // an incomplete backup and must not silently remove an expiry.
    #[serde(deserialize_with = "Deserialize::deserialize")]
    expires_at_ms: Option<u64>,
    dump_base64: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Archive {
    format: String,
    entries: Vec<Record>,
}
impl Archive {
    pub fn read(path: &Path) -> Result<Self> {
        ensure!(path.is_file(), tr("请选择普通文件"));
        let file = std::fs::File::open(path).context(tr("无法打开导入文件"))?;
        let metadata = file.metadata()?;
        ensure!(metadata.is_file(), tr("请选择普通文件"));
        ensure!(
            metadata.len() <= LIMIT as u64,
            tr("导入文件超过 64 MiB，请分批导入")
        );
        let mut bytes = Vec::new();
        file.take(LIMIT as u64 + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= LIMIT, tr("导入文件超过 64 MiB，请分批导入"));
        let data: Self =
            serde_json::from_slice(&bytes).context(tr("请选择 RD 导出的 JSON 备份"))?;
        ensure!(data.format == FORMAT, tr("不支持此备份版本"));
        ensure!(
            (1..=MAX_KEYS).contains(&data.entries.len()),
            tr("备份需包含 1 到 100000 个 Key")
        );
        let mut seen = HashSet::new();
        for (i, record) in data.entries.iter().enumerate() {
            let key = record
                .key
                .bytes()
                .with_context(|| tf!("第 {} 项名称无效", "Invalid name at item {}", i + 1))?;
            ensure!(
                seen.insert(key),
                tf!(
                    "第 {} 项的 Key 重复，未导入",
                    "Duplicate key at item {}. Import canceled.",
                    i + 1
                )
            );
            let raw = STANDARD.decode(&record.dump_base64).with_context(|| {
                tf!(
                    "第 {} 项的内容编码无效",
                    "Invalid encoding at item {}",
                    i + 1
                )
            })?;
            ensure!(
                raw.len() >= 11,
                tf!(
                    "第 {} 项不是完整的 Redis 序列化值",
                    "Incomplete Redis serialization at item {}",
                    i + 1
                )
            );
            ensure!(
                record.expires_at_ms.is_none_or(|v| v <= i64::MAX as u64),
                tr("无效的过期时间")
            );
        }
        Ok(data)
    }
    fn write(&self, path: &Path) -> Result<()> {
        ensure!(!self.entries.is_empty(), tr("没有可导出的 Key，未创建文件"));
        let bytes = serde_json::to_vec_pretty(self)?;
        ensure!(bytes.len() <= LIMIT, tr("备份超过 64 MiB，请分批导出"));
        // Commit the complete file only, without overwriting a concurrent save.
        let mut file = tempfile::NamedTempFile::new_in(path.parent().context(tr("保存路径无效"))?)?;
        file.write_all(&bytes)?;
        file.as_file().sync_all()?;
        file.persist_noclobber(path)
            .context(tr("保存失败，请检查目录权限并使用未占用的文件名"))?;
        Ok(())
    }
    pub fn count(&self) -> usize {
        self.entries.len()
    }
    pub fn entry(&self, index: usize) -> (Vec<u8>, &str) {
        let r = &self.entries[index];
        (r.key.bytes().expect("validated key"), r.kind.as_str())
    }
}
#[derive(Clone)]
pub struct Target {
    pub key: Vec<u8>,
    pub kind: String,
}
pub enum Operation {
    Delete(Vec<Target>),
    CopyToDb(Vec<Target>, u32),
    Ttl(Vec<Target>, Option<u64>),
    Export(Vec<Target>, PathBuf),
    Import(Arc<Archive>, String),
}
impl Operation {
    pub fn count(&self) -> usize {
        match self {
            Self::CopyToDb(items, _)
            | Self::Delete(items)
            | Self::Ttl(items, _)
            | Self::Export(items, _) => items.len(),
            Self::Import(file, _) => file.count(),
        }
    }
    pub fn risk(&self) -> Risk {
        if matches!(self, Self::Export(..)) {
            Risk::Read
        } else {
            Risk::Confirm
        }
    }
}
#[derive(Default)]
pub struct Progress {
    processed: AtomicUsize,
    stop: AtomicBool,
}
impl Progress {
    pub fn processed(&self) -> usize {
        self.processed.load(Ordering::Relaxed)
    }
    pub fn cancel(&self) {
        self.stop.store(true, Ordering::Relaxed)
    }
    pub fn cancelled(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}
pub enum Outcome {
    Deleted,
    Copied,
    Ttl(i64),
    Imported,
    Exported,
    Skipped(String),
    Failed(String),
}
pub struct Report {
    pub uncertain: bool,
    pub items: Vec<(Vec<u8>, Outcome)>,
    pub total: usize,
    pub file: Option<PathBuf>,
}
impl Client {
    async fn snapshot(&mut self, key: &[u8]) -> Result<Option<Record>> {
        let mut conn = self.conn(key).await?;
        let (raw, ttl, bytes): (String, i64, Option<Vec<u8>>) = redis::pipe()
            .atomic()
            .cmd("TYPE")
            .arg(key)
            .cmd("PTTL")
            .arg(key)
            .cmd("DUMP")
            .arg(key)
            .query_async(&mut conn)
            .await?;
        let Some(bytes) = bytes.filter(|_| ttl != -2) else {
            return Ok(None);
        };
        ensure!(
            bytes.len() <= LIMIT * 3 / 4,
            tr("单个 Key 超过备份大小限制")
        );
        let expires_at_ms = if ttl < 0 {
            None
        } else {
            Some(
                now_ms()?
                    .checked_add(ttl as u64)
                    .context(tr("过期时间过长"))?,
            )
        };
        Ok(Some(Record {
            key: Name::encode(key),
            kind: data::kind(&raw),
            expires_at_ms,
            dump_base64: STANDARD.encode(bytes),
        }))
    }
    async fn restore_record(&mut self, key: &[u8], record: &Record) -> Result<Outcome> {
        let payload = STANDARD.decode(&record.dump_base64)?;
        let mut conn = self.conn(key).await?;
        let ttl = if let Some(deadline) = record.expires_at_ms {
            let left = deadline.saturating_sub(now_ms()?);
            if left == 0 {
                return Ok(Outcome::Skipped(tr("已过期").into()));
            }
            left
        } else {
            0
        };
        // Do not send REPLACE. The existence check and write are atomic in Redis.
        match cmd("RESTORE")
            .arg(key)
            .arg(ttl)
            .arg(payload)
            .query_async::<()>(&mut conn)
            .await
        {
            Ok(()) => Ok(Outcome::Imported),
            Err(e) if e.code() == Some("BUSYKEY") => Ok(Outcome::Skipped(tr("目标已存在").into())),
            Err(e) => Err(e.into()),
        }
    }
    async fn update_target(
        &self,
        writers: &mut HashMap<String, Node>,
        t: &Target,
        action: Action,
    ) -> Result<Outcome> {
        // WATCH is local to the writer. Only put a connection back after EXEC.
        let addr = self.address(&t.key)?;
        let mut writer = match writers.remove(&addr) {
            Some(node) => node,
            None => dial(&addr, &self.p, &self.s, false).await?,
        };
        let m = Change::for_key(t.key.clone(), t.kind.clone(), action);
        let saved = self.save_on(&m, &mut writer.conn).await?;
        if matches!(saved, Saved::Done | Saved::Ttl(_)) {
            writers.insert(addr, writer);
        }
        Ok(match saved {
            Saved::Done if matches!(m.action, Action::CopyToDb(..)) => Outcome::Copied,
            Saved::Done => Outcome::Deleted,
            Saved::Ttl(ms) => Outcome::Ttl(ms),
            Saved::Conflict(msg) => Outcome::Skipped(msg),
            Saved::Missing => Outcome::Skipped(tr("Key 已不存在").into()),
            _ => bail!(tr("未预期的写入结果")),
        })
    }
    pub async fn bulk(&mut self, op: Operation, progress: &Progress) -> Result<Report> {
        let total = op.count();
        ensure!(total > 0, tr("请选择 Key"));
        if let Operation::CopyToDb(_, db) = &op {
            ensure!(
                self.p.mode != desk_core::Mode::Cluster
                    && *db != self.p.db
                    && *db <= i32::MAX as u32,
                tr("请选择同一实例的其他 DB")
            );
        }
        if let Operation::Export(_, path) = &op {
            ensure!(total <= MAX_KEYS, tr("每份备份最多 100000 项"));
            ensure!(!path.try_exists()?, tr("目标文件已存在，请更换文件名"));
        }
        if let Operation::Import(_, prefix) = &op {
            ensure!(
                prefix.len().saturating_mul(total) <= LIMIT,
                tr("目标前缀总长度过大，请缩短或分批导入")
            );
        }
        if let Operation::Ttl(_, Some(seconds)) = &op {
            ensure!(
                (1..=i32::MAX as u64).contains(seconds),
                tr("无效的过期时间")
            );
        }
        let mut archive = Archive {
            format: FORMAT.into(),
            entries: vec![],
        };
        let mut writers = HashMap::new();
        let mut size = 0;
        let mut report = Report {
            uncertain: false,
            items: Vec::new(),
            total,
            file: None,
        };
        for i in 0..total {
            if progress.cancelled() {
                break;
            }
            let (key, result) = match &op {
                Operation::Import(data, prefix) => {
                    let item = &data.entries[i];
                    let mut key = prefix.as_bytes().to_vec();
                    key.extend(item.key.bytes()?);
                    let result = self.restore_record(&key, item).await;
                    (key, result)
                }
                Operation::Export(items, _) => {
                    let key = &items[i].key;
                    let result = match self.snapshot(key).await {
                        Ok(Some(record)) => {
                            size += record.dump_base64.len() + key.len();
                            ensure!(size <= LIMIT, tr("备份超过 64 MiB，未创建文件，请分批导出"));
                            archive.entries.push(record);
                            Ok(Outcome::Exported)
                        }
                        Ok(None) => Ok(Outcome::Skipped(tr("Key 已不存在").into())),
                        Err(e) => Err(e),
                    };
                    (key.clone(), result)
                }
                Operation::CopyToDb(items, db) => {
                    let t = &items[i];
                    (
                        t.key.clone(),
                        self.update_target(&mut writers, t, Action::CopyToDb(t.key.clone(), *db))
                            .await,
                    )
                }
                Operation::Delete(items) => {
                    let t = &items[i];
                    (
                        t.key.clone(),
                        self.update_target(&mut writers, t, Action::Delete).await,
                    )
                }
                Operation::Ttl(items, seconds) => {
                    let t = &items[i];
                    let expiry = seconds.map_or(Expiry::Persist, Expiry::After);
                    (
                        t.key.clone(),
                        self.update_target(&mut writers, t, Action::Expire(expiry))
                            .await,
                    )
                }
            };
            let offline = result.as_ref().is_err_and(|e| {
                e.is::<std::io::Error>()
                    || e.is::<tokio::time::error::Elapsed>()
                    || e.downcast_ref::<redis::RedisError>().is_some_and(|r| {
                        r.is_io_error() || r.is_timeout() || r.is_connection_dropped()
                    })
            });
            report.uncertain |= offline || result.as_ref().is_err_and(uncertain);
            let outcome = result.unwrap_or_else(|e| {
                if offline {
                    Outcome::Failed(tf!(
                        "连接异常，已停止后续操作。请核对结果 · {e:#}",
                        "Connection error. Stopped. Verify the result · {e:#}"
                    ))
                } else {
                    Outcome::Failed(format!("{e:#}"))
                }
            });
            report.items.push((key, outcome));
            progress.processed.store(i + 1, Ordering::Relaxed);
            if offline {
                if matches!(op, Operation::Export(..)) {
                    bail!(tr("连接异常，导出中止，未创建文件"));
                }
                break;
            }
        }
        if let Operation::Export(_, path) = op {
            if report.items.len() < total {
                bail!(tr("已取消导出，未创建文件"));
            }
            if !archive.entries.is_empty() {
                report.file = Some(path.clone());
                tokio::task::spawn_blocking(move || archive.write(&path)).await??;
            }
        }
        Ok(report)
    }
}

mod transfer;
pub use transfer::{CopyItem, CopyPlan};
