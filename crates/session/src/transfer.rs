//! Only the destination worker can supply its live profile and credentials.
//! The UI receives a one-use plan, never the password of a parked session.
use super::*;
use desk_core::i18n::tr;
use desk_redis_client::{CopyItem, CopyPlan};
use tokio::sync::oneshot;

pub struct DestinationRequest(oneshot::Sender<Result<(Profile, Secrets)>>);
pub struct Destination {
    epoch: Arc<AtomicU64>,
    session: u64,
    db: u32,
    reply: oneshot::Receiver<Result<(Profile, Secrets)>>,
}
pub struct Transfer {
    pub(crate) plan: CopyPlan,
    target_epoch: Arc<AtomicU64>,
    target_session: u64,
    source_epoch: Arc<AtomicU64>,
    source_session: u64,
    source_db: u32,
    profile: Profile,
}
impl Transfer {
    pub fn target(&self) -> &Profile {
        &self.profile
    }
    pub fn items(&self) -> &[CopyItem] {
        self.plan.items()
    }
    pub fn keep_ttl(&self) -> bool {
        self.plan.keep_ttl()
    }
    pub fn current(&self) -> bool {
        self.source_epoch.load(Ordering::SeqCst) == self.source_session
            && self.target_epoch.load(Ordering::SeqCst) == self.target_session
    }
    pub(super) async fn execute(
        self,
        active: &Active,
        epoch: &AtomicU64,
        progress: &Progress,
        unlock: bool,
        confirmed: bool,
    ) -> Result<Report> {
        ensure!(
            std::ptr::eq(self.source_epoch.as_ref(), epoch)
                && self.current()
                && self.source_db == active.profile.db,
            tr("连接或 DB 已变化，请重新预览")
        );
        // This grant belongs to this frozen copy only. Never unlock the parked worker.
        let mut guard = Guard::new(self.profile.production);
        if unlock {
            guard.unlock();
        }
        guard.check(Risk::Confirm, confirmed)?;
        self.plan
            .apply(progress, || {
                self.source_epoch.load(Ordering::SeqCst) == self.source_session
                    && self.target_epoch.load(Ordering::SeqCst) == self.target_session
            })
            .await
    }
}
impl Worker {
    pub fn copy_destination(&self, db: u32) -> Result<Destination> {
        let (sender, reply) = oneshot::channel();
        let session = self.current();
        self.tx
            .try_send((
                session,
                None,
                Request::Destination(DestinationRequest(sender)),
            ))
            .map_err(|_| anyhow::anyhow!(tr("目标连接忙，请稍后重试")))?;
        Ok(Destination {
            epoch: self.epoch.clone(),
            session,
            db,
            reply,
        })
    }
}
impl DestinationRequest {
    pub(super) fn respond(self, active: Option<&Active>) {
        let _ = self.0.send(
            active
                .map(|a| (a.profile.clone(), a.secrets.clone()))
                .context(tr("目标连接已断开")),
        );
    }
}
impl Destination {
    pub(super) async fn prepare(
        self,
        active: &mut Active,
        epoch: (&Arc<AtomicU64>, u64),
        keys: Vec<Vec<u8>>,
        name: String,
        keep: bool,
        progress: &Progress,
    ) -> Result<Transfer> {
        ensure!(
            !Arc::ptr_eq(epoch.0, &self.epoch),
            tr("同一连接请使用跨库复制")
        );
        let (mut profile, secrets) = self
            .reply
            .await
            .context(tr("目标连接发生变化，请重新选择"))??;
        ensure!(
            self.epoch.load(Ordering::SeqCst) == self.session,
            tr("目标已重连，请重试")
        );
        profile.db = self.db;
        profile.validate()?;
        let dest = Client::open(profile.clone(), secrets)
            .await
            .context(tr("无法连接目标库"))?;
        let plan = active
            .client
            .prepare_copy(dest, keys, name, keep, progress)
            .await?;
        let ready = Transfer {
            plan,
            target_epoch: self.epoch,
            target_session: self.session,
            source_epoch: epoch.0.clone(),
            source_session: epoch.1,
            source_db: active.profile.db,
            profile,
        };
        ensure!(ready.current(), tr("会话已变化，请重新预览"));
        Ok(ready)
    }
}
