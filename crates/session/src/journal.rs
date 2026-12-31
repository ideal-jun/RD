//! Receipts are scoped to the worker and selected database. Automatic reconnects
//! keep the in-memory evidence. Explicit disconnects destroy the entire journal.
use super::*;
use desk_core::i18n::tr;
use desk_core::tf;
use desk_redis_client::{
    Action, Outcome, Settlement, Snapshot, Verification, WriteTrace, uncertain,
};
use desk_storage::{HISTORY_LIMIT, Receipt, WriteState as State, now_ms, same_connection};
use std::{
    collections::VecDeque,
    time::{SystemTime, UNIX_EPOCH},
};

pub struct JournalRow {
    pub images: Option<(
        desk_redis_client::ImageInfo,
        Option<desk_redis_client::ImageInfo>,
    )>,
    pub receipt: Receipt,
    pub available: bool,
    pub restorable: bool,
    pub remaining: u64,
    pub reason: String,
}
pub struct History {
    pub rows: Vec<JournalRow>,
    pub persistent: bool,
    pub degraded: bool,
}
struct Record {
    receipt: Receipt,
    image: Option<Snapshot>,
    reason: String,
}
impl Record {
    fn row(&self) -> JournalRow {
        JournalRow {
            images: self.image.as_ref().map(Snapshot::images),
            receipt: self.receipt.clone(),
            available: self.image.is_some(),
            restorable: self.image.as_ref().is_some_and(Snapshot::restorable),
            remaining: self.image.as_ref().map_or(0, Snapshot::remaining_secs),
            reason: self.reason.clone(),
        }
    }
    fn evict(&mut self, reason: &str) {
        self.image = None;
        self.reason = reason.into();
    }
}
#[derive(Default)]
pub(super) struct Journal {
    db: Option<Store>,
    degraded: bool,
    recent: VecDeque<Record>,
}
fn key_name(key: &[u8]) -> String {
    if key.is_empty() {
        return tr("(空 Key)").into();
    }
    let s = match std::str::from_utf8(key) {
        Ok(s) if !s.chars().any(char::is_control) => s,
        _ => return tf!("二进制 Key · {} B", "Binary key · {} B", key.len()),
    };
    let mut short = s.chars().take(160).collect::<String>();
    if short.len() != s.len() {
        short.push('…');
    }
    short
}
fn describe(r: &Request) -> Option<(&'static str, String)> {
    use Request as R;
    Some(match r {
        R::Save(m, _) => {
            let mut scope = key_name(&m.key);
            let op = match &m.action {
                Action::Create | Action::CreateRows(_) => tr("新建 Key"),
                Action::Delete => tr("删除 Key"),
                Action::Update => tr("编辑值"),
                Action::Remove => tr("删除成员"),
                Action::Rename(_) => tr("成员改名"),
                Action::RenameKey(to) => {
                    scope += &format!(" → {}", key_name(to.as_bytes()));
                    tr("重命名 Key")
                }
                Action::CloneKey(to) => {
                    scope += &format!(" → {}", key_name(to.as_bytes()));
                    tr("复制 Key")
                }
                Action::CopyToDb(to, db) => {
                    scope += &format!(" → DB {db} / {}", key_name(to));
                    tr("跨库复制")
                }
                Action::Expire(_) => tr("修改 TTL"),
                Action::PatchHash(rows) => {
                    scope += &tf!(" · {} 个字段", " · {} fields", rows.len());
                    tr("保存表格")
                }
                Action::Append => tr("添加成员"),
                Action::AppendRows(rows, _) => {
                    scope += &tf!(" · {} 项", " · {} items", rows.len());
                    tr("批量添加")
                }
                Action::GroupAdd => tr("创建消费组"),
                Action::GroupDelete => tr("删除消费组"),
            };
            (op, scope)
        }
        R::Bulk(op, _, _) => {
            let name = match op {
                Operation::Export(..) => return None,
                Operation::Ttl(..) => tr("批量 TTL"),
                Operation::Import(..) => tr("批量导入"),
                Operation::Delete(..) => tr("批量删除"),
                Operation::CopyToDb(..) => tr("批量复制"),
            };
            let mut scope = tf!("{} 个 Key", "{} keys", op.count());
            if let Operation::CopyToDb(_, db) = op {
                scope += &format!(" → DB {db}");
            }
            (name, scope)
        }
        R::Copy(plan, ..) => (
            tr("跨实例复制"),
            tf!(
                "{} 个 Key → {} / DB {}",
                "{} keys → {} / DB {}",
                plan.items().len(),
                plan.target().name,
                plan.target().db
            ),
        ),
        R::Publish(..) => (tr("发布消息"), tr("1 个频道").into()),
        R::Settle(m, _) => (
            if matches!(m.action, Settlement::Ack) {
                tr("确认消息")
            } else {
                tr("重新分配")
            },
            tf!(
                "{} · {} 条",
                "{} · {} entries",
                key_name(&m.key),
                m.entries.len()
            ),
        ),
        R::CloseClient(p, _) => (tr("断开客户端"), tf!("客户端 #{}", "Client #{}", p.id)),
        R::Script(s, _) if s.risk() != Risk::Read => (tr("控制台"), s.audit_scope()),
        R::Command(line, _) if command_risk(line).ok()? != Risk::Read => {
            (tr("控制台"), script::safe_verb(&parse(line).ok()?))
        }
        _ => return None,
    })
}
fn error_state(e: &anyhow::Error) -> State {
    if uncertain(e) {
        State::Unknown
    } else {
        State::Failed
    }
}
fn result_of(result: &Result<Event>, total: Option<usize>) -> (State, String) {
    use State::*;
    let status = match result {
        Err(e) => error_state(e),
        Ok(Event::Saved(Saved::Done | Saved::Emptied | Saved::Ttl(_) | Saved::Added(_))) => Success,
        Ok(Event::Saved(_)) => return (Failed, tr("数据冲突或目标不存在，未写入").into()),
        Ok(Event::Lost(_)) => Failed,
        Ok(Event::Ran(r)) => {
            let s = if r.uncertain {
                Unknown
            } else if r.completed == r.total && !r.error {
                Success
            } else if r.completed > 0 {
                Partial
            } else {
                Failed
            };
            return (
                s,
                tf!(
                    "已完成 {} / {} 条命令",
                    "Completed {} / {} commands",
                    r.completed,
                    r.total
                ),
            );
        }
        Ok(Event::Finished(r)) => {
            let done = r
                .items
                .iter()
                .filter(|(_, o)| !matches!(o, Outcome::Failed(_) | Outcome::Skipped(_)))
                .count();
            return (
                if r.uncertain {
                    Unknown
                } else if done == r.total {
                    Success
                } else if done == 0 {
                    Failed
                } else {
                    Partial
                },
                tf!(
                    "成功 {done} / {}，跳过或失败 {}，未执行 {}",
                    "{done} / {} succeeded, {} skipped or failed, {} pending",
                    r.total,
                    r.items.len() - done,
                    r.total - r.items.len()
                ),
            );
        }
        Ok(
            Event::Published(Err(e))
            | Event::Settled(Err(e))
            | Event::ClientClosed(Err(e))
            | Event::Restored(Err(e)),
        ) => error_state(e),
        Ok(Event::Published(Ok(n))) => {
            return (
                Success,
                tf!("Redis 返回 {n} 个接收者", "Redis reported {n} recipients"),
            );
        }
        Ok(Event::Settled(Ok(n))) => {
            return (
                if Some(*n) == total { Success } else { Partial },
                tf!("已处理 {n} 条", "Processed {n}"),
            );
        }
        _ => Success,
    };
    (
        status,
        match status {
            Success => tr("Redis 已返回成功"),
            Failed => tr("请求失败或被保护规则拦截"),
            Unknown => tr("未获完整回执，请先核对，切勿直接重试"),
            Partial => tr("部分操作完成"),
        }
        .into(),
    )
}

impl Journal {
    pub fn connect(&mut self, p: &Profile) {
        if p.id.is_empty() || p.id.starts_with("cli-") {
            return;
        }
        let saved = || -> Result<Option<Store>> {
            let store = Store::open()?;
            Ok(store
                .list()?
                .iter()
                .any(|s| same_connection(s, p))
                .then_some(store))
        };
        match saved() {
            Ok(db) => self.db = db,
            Err(_) => self.degraded = true,
        }
    }
    fn persist(&mut self, p: &Profile, r: &Receipt) {
        if let Some(db) = &self.db
            && db.write_receipt(p, r).is_err()
        {
            self.degraded = true;
        }
    }
    fn start(&mut self, p: &Profile, operation: &str, scope: String) -> Receipt {
        let r = Receipt {
            id: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos() as i64,
            at: now_ms(),
            db: p.db,
            operation: operation.into(),
            scope,
            state: State::Unknown,
            outcome: tr("尚未取得回执，请先核对").into(),
        };
        self.persist(p, &r);
        r
    }
    fn finish(
        &mut self,
        p: &Profile,
        mut receipt: Receipt,
        mut trace: WriteTrace,
        status: (State, String),
    ) {
        (receipt.state, receipt.outcome) = status;
        self.persist(p, &receipt);
        if receipt.state == State::Failed || (receipt.state == State::Unknown && !trace.submitted) {
            trace.snapshot = None;
            trace.reason = tr("没有可核对的写入快照");
        }
        self.recent.push_front(Record {
            receipt,
            image: trace.snapshot,
            reason: trace.reason.into(),
        });
        self.recent.truncate(HISTORY_LIMIT);
        self.prune();
    }
    pub fn prune(&mut self) {
        let mut used = 0;
        for r in &mut self.recent {
            if let Some(s) = &r.image {
                if s.expired() {
                    r.evict(tr("会话快照已超时"));
                } else if used + s.size() > 16 * 1024 * 1024 {
                    r.evict(tr("快照已达到内存上限"));
                } else {
                    used += s.size();
                }
            }
        }
    }
    fn list(&mut self, p: &Profile, clear: bool) -> Result<History> {
        if clear {
            if let Some(db) = &self.db {
                db.clear_receipts(p)?;
            }
            self.recent.retain(|r| r.receipt.db != p.db);
        }
        self.prune();
        let mut rows = self
            .recent
            .iter()
            .filter(|r| r.receipt.db == p.db)
            .map(Record::row)
            .collect::<Vec<_>>();
        if let Some(db) = &self.db {
            match db.receipts(p) {
                Ok(past) => {
                    for r in past {
                        if !rows.iter().any(|row| row.receipt.id == r.id) {
                            rows.push(JournalRow {
                                images: None,
                                receipt: r,
                                available: false,
                                restorable: false,
                                remaining: 0,
                                reason: tr("仅保留了操作摘要，快照已释放").into(),
                            });
                        }
                    }
                }
                Err(_) => self.degraded = true,
            }
        }
        rows.sort_by_key(|r| std::cmp::Reverse(r.receipt.id));
        rows.truncate(HISTORY_LIMIT);
        Ok(History {
            rows,
            persistent: self.db.is_some(),
            degraded: self.degraded,
        })
    }
    fn find(&self, db: u32, id: i64) -> Result<&Snapshot> {
        self.recent
            .iter()
            .find(|r| r.receipt.db == db && r.receipt.id == id)
            .and_then(|r| r.image.as_ref())
            .filter(|s| !s.expired())
            .context(tr("记录不属于当前库或快照已释放，请刷新"))
    }
    async fn check(&mut self, a: &mut Active, id: i64) -> Result<Verification> {
        let image = self.find(a.profile.db, id)?;
        a.client.verify_snapshot(image).await
    }
    async fn restore(
        &mut self,
        a: &mut Active,
        id: i64,
        confirmed: bool,
        trace: &mut WriteTrace,
    ) -> Result<(Vec<u8>, bool)> {
        a.guard.check(Risk::Confirm, confirmed)?;
        let image = self.find(a.profile.db, id)?;
        let key = image.key().to_vec();
        let removed = image.images().0.expires == -2;
        let result = a.client.restore_snapshot(image).await;
        if (result.is_ok() || result.as_ref().is_err_and(uncertain))
            && let Some(old) = self.recent.iter_mut().find(|r| r.receipt.id == id)
        {
            trace.submitted = true;
            trace.snapshot = old.image.take().map(Snapshot::into_recovery);
            old.evict(tr("已提交恢复，请在对应的恢复记录中核对结果"));
        }
        result.map(|()| (key, removed))
    }
    pub async fn dispatch(
        &mut self,
        active: &mut Option<Active>,
        req: Request,
        epoch: (&Arc<AtomicU64>, u64),
    ) -> Result<Event> {
        let mut trace = WriteTrace::default();
        if matches!(req, Request::Connect(..) | Request::Disconnect) {
            let event = run(active, req, epoch, &mut trace).await;
            *self = Self::default();
            if let Some(a) = active {
                self.connect(&a.profile);
            }
            return event;
        }
        let Some(a) = active else {
            return run(active, req, epoch, &mut trace).await;
        };
        match req {
            Request::History => return Ok(Event::History(self.list(&a.profile, false))),
            Request::ClearReceipts(confirmed) => {
                return Ok(Event::History(if confirmed {
                    self.list(&a.profile, true)
                } else {
                    Err(anyhow::anyhow!(tr("清空操作记录需要确认")))
                }));
            }
            Request::Verify(id) => return Ok(Event::Verified(id, self.check(a, id).await)),
            Request::Restore(id, confirmed) => {
                let scope = self
                    .find(a.profile.db, id)
                    .map(|s| key_name(s.key()))
                    .unwrap_or_else(|_| tr("快照已失效").into());
                let r = self.start(&a.profile, tr("恢复快照"), scope);
                let reply = if a.profile.production && a.client.ping().await.is_err() {
                    a.guard.lock();
                    Ok(Event::Lost(tr("恢复前连接中断，已取消操作").into()))
                } else {
                    Ok(Event::Restored(
                        self.restore(a, id, confirmed, &mut trace).await,
                    ))
                };
                self.finish(&a.profile, r, trace, result_of(&reply, None));
                return reply;
            }
            Request::Tick(..) => self.prune(),
            _ => {}
        }
        let count = if let Request::Settle(m, _) = &req {
            Some(m.entries.len())
        } else {
            None
        };
        let save = matches!(req, Request::Save(..));
        let row = describe(&req).map(|(op, scope)| self.start(&a.profile, op, scope));
        let reply = run(active, req, epoch, &mut trace).await;
        if let (Some(r), Some(a)) = (row, active) {
            // Failure before EXEC means no editor mutation was submitted.
            let status = if save && !trace.submitted && reply.is_err() {
                (State::Failed, tr("提交前检查失败，未执行写入").into())
            } else {
                result_of(&reply, count)
            };
            self.finish(&a.profile, r, trace, status);
        }
        reply
    }
}
