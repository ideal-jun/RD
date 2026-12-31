//! A bounded, memory-only snapshot. Confirmation consumes the exact preview.
//! The source is never modified and target RESTORE never uses REPLACE.
use super::*;
use desk_core::i18n::tr;
use desk_core::tf;

pub struct CopyItem {
    pub source: Vec<u8>,
    pub target: Vec<u8>,
    pub kind: String,
    pub expires_at_ms: Option<u64>,
    pub skip: Option<&'static str>,
    snapshot: Option<Record>,
}
pub struct CopyPlan {
    destination: Client,
    items: Vec<CopyItem>,
    keep_ttl: bool,
}
impl CopyPlan {
    pub fn items(&self) -> &[CopyItem] {
        &self.items
    }
    pub fn keep_ttl(&self) -> bool {
        self.keep_ttl
    }
    pub async fn apply(
        mut self,
        progress: &Progress,
        current: impl Fn() -> bool,
    ) -> Result<Report> {
        ensure!(current(), tr("会话已变更，请重新预览"));
        self.destination
            .ping()
            .await
            .context(tr("目标连接中断，未执行复制"))?;
        let mut report = Report {
            uncertain: false,
            total: self.items.len(),
            items: vec![],
            file: None,
        };
        for mut item in self.items {
            if progress.cancelled() || !current() {
                break;
            }
            let outcome = if let Some(why) = item.skip {
                Outcome::Skipped(why.into())
            } else if let Some(mut record) = item.snapshot.take() {
                if record
                    .expires_at_ms
                    .is_some_and(|end| now_ms().map_or(true, |t| t >= end))
                {
                    Outcome::Skipped(tr("预览后已过期").into())
                } else {
                    if !self.keep_ttl {
                        record.expires_at_ms = None;
                    }
                    match self.destination.restore_record(&item.target, &record).await {
                        Ok(Outcome::Imported) => Outcome::Copied,
                        Ok(other) => other,
                        Err(e) => {
                            report.uncertain = crate::uncertain(&e);
                            Outcome::Failed(tf!(
                                "已停止，请核对目标 Key · {e:#}",
                                "Stopped. Check target key · {e:#}"
                            ))
                        }
                    }
                }
            } else {
                bail!(tr("复制预览缺少内容"))
            };
            let stop = matches!(outcome, Outcome::Failed(_));
            report.items.push((item.target, outcome));
            progress
                .processed
                .store(report.items.len(), Ordering::Relaxed);
            if stop {
                break;
            }
        }
        Ok(report)
    }
}

impl Client {
    pub async fn prepare_copy(
        &mut self,
        mut destination: Client,
        keys: Vec<Vec<u8>>,
        name: String,
        keep_ttl: bool,
        progress: &Progress,
    ) -> Result<CopyPlan> {
        ensure!(
            (1..=1000).contains(&keys.len()),
            tr("一次复制 1 到 1000 个 Key，请分批处理")
        );
        ensure!(name.len() <= 4096, tr("目标名称或前缀过长"));
        let single = keys.len() == 1;
        let mut items = Vec::with_capacity(keys.len());
        let mut checked = HashSet::new();
        let mut unique = HashSet::new();
        let mut size = 0;
        for source in keys {
            ensure!(!progress.cancelled(), tr("已取消预览，未写入目标库"));
            let target = if single && !name.is_empty() {
                name.as_bytes().to_vec()
            } else {
                [name.as_bytes(), &source].concat()
            };
            ensure!(unique.insert(target.clone()), tr("目标 Key 重复"));
            let mut snapshot = self
                .snapshot(&source)
                .await
                .context(tr("无法读取源数据，请检查 DUMP 和事务权限"))?;
            let mut item = CopyItem {
                source,
                target,
                kind: String::new(),
                expires_at_ms: None,
                skip: None,
                snapshot: None,
            };
            if let Some(record) = &snapshot {
                item.kind = record.kind.clone();
                item.expires_at_ms = record.expires_at_ms;
                let mut conn = destination.conn(&item.target).await?;
                if cmd("EXISTS")
                    .arg(&item.target)
                    .query_async::<bool>(&mut conn)
                    .await?
                {
                    item.skip = Some(tr("目标已存在"));
                } else if !TYPES.contains(&record.kind.as_str()) {
                    item.skip = Some(tr("未支持的模块类型"));
                } else {
                    let address = destination.address(&item.target)?;
                    let probe = if record.kind == "json" {
                        "JSON.SET"
                    } else {
                        "RESTORE"
                    };
                    for verb in ["RESTORE", probe] {
                        if checked.insert((address.clone(), verb)) {
                            let info = cmd("COMMAND")
                                .arg("INFO")
                                .arg(verb)
                                .query_async::<Value>(&mut conn)
                                .await
                                .context(tr("无法校验目标命令，请检查 COMMAND INFO 权限"))?;
                            ensure!(
                                !matches!(at(&info, 0)?, Value::Nil),
                                tf!(
                                    "目标节点不支持 {verb}，未写入",
                                    "Target does not support {verb}. Nothing written."
                                )
                            );
                        }
                    }
                    size += record.dump_base64.len();
                    item.snapshot = snapshot.take();
                }
            } else {
                item.skip = Some(tr("源 Key 已不存在"));
            }
            size += item.source.len() + item.target.len();
            ensure!(size <= LIMIT, tr("复制预览超过 64 MiB，请分批执行"));
            items.push(item);
            progress.processed.store(items.len(), Ordering::Relaxed);
        }
        ensure!(!progress.cancelled(), tr("已取消预览，未写入目标库"));
        Ok(CopyPlan {
            destination,
            items,
            keep_ttl,
        })
    }
}
