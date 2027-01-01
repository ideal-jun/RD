use super::*;
use desk_updater::{Package, Release};
use serde::{Deserialize, Serialize};
use std::time::Instant;

const DAY: u64 = 86400;
fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Preferences {
    disabled: bool,
    last_attempt: u64,
    last_success: u64,
    known_version: String,
    checked_from: String,
    skipped: String,
    later: String,
    remind_at: u64,
}
impl Preferences {
    fn due(&self, at: u64) -> bool {
        !self.disabled && (self.last_attempt > at || at.saturating_sub(self.last_attempt) >= DAY)
    }
    fn show(&self, version: &str, at: u64) -> bool {
        version != self.skipped && (self.later != version || at >= self.remind_at)
    }
}

pub enum Phase {
    Idle,
    Checking,
    Current,
    Available(Release),
    Downloading(Release, u64, Instant, tokio::task::AbortHandle),
    Ready(Release, Package),
    Failed(String, Option<Release>),
}
pub struct Updates {
    pub visible: bool,
    pub phase: Phase,
    pub warning: Option<String>,
    prefs: Preferences,
    next_poll: Instant,
    job: u64,
}

impl Updates {
    pub fn new(store: Option<&Store>) -> Self {
        let prefs = store
            .and_then(|s| s.update_preferences().ok().flatten())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Self {
            visible: false,
            phase: Phase::Idle,
            warning: None,
            prefs,
            next_poll: Instant::now() + Duration::from_secs(5),
            job: 0,
        }
    }
    pub fn automatic(&self) -> bool {
        !self.prefs.disabled
    }
    pub fn last_check(&self) -> Option<String> {
        let ts = self.prefs.last_success;
        if ts == 0 {
            return None;
        }
        chrono::DateTime::from_timestamp(ts as i64, 0).map(|d| {
            d.with_timezone(&chrono::Local)
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
    }
    pub fn badge(&self) -> Option<String> {
        match &self.phase {
            Phase::Idle
                if self.prefs.checked_from == env!("CARGO_PKG_VERSION")
                    && !self.prefs.known_version.is_empty()
                    && self.prefs.show(&self.prefs.known_version, now()) =>
            {
                Some(format!("↑ {}", self.prefs.known_version))
            }
            Phase::Available(r) if self.prefs.show(r.version(), now()) => {
                Some(format!("↑ {}", r.version()))
            }
            Phase::Downloading(r, n, ..) => Some(format!("↓ {}%", n * 100 / r.size())),
            Phase::Ready(r, _) if r.installer() => Some(tf!("重启更新", "Restart to update")),
            Phase::Ready(..) => Some(tf!("已下载", "Downloaded")),
            Phase::Failed(_, Some(_)) => Some(tf!("下载失败", "Download failed")),
            _ => None,
        }
    }
}

impl Desk {
    fn save_updates(&mut self) {
        let save = || -> Result<()> {
            self.store
                .as_ref()
                .context("Storage unavailable")?
                .set_update_preferences(&serde_json::to_string(&self.updates.prefs)?)
        };
        if let Err(e) = save() {
            self.storage_error = Some(tf!(
                "更新偏好未保存 · {e}",
                "Update preferences not saved · {e}"
            ))
        }
    }
    pub fn toggle_updates(&mut self, _: &mut Window, _: &mut Cx) {
        self.updates.prefs.disabled = !self.updates.prefs.disabled;
        self.save_updates();
    }
    pub fn poll_updates(&mut self, c: &mut Cx) {
        if Instant::now() < self.updates.next_poll {
            return;
        }
        self.updates.next_poll = Instant::now() + Duration::from_secs(60);
        if self.updates.prefs.due(now())
            && !self.updates.visible
            && !matches!(
                self.updates.phase,
                Phase::Ready(..) | Phase::Failed(_, Some(_))
            )
        {
            self.check_updates(c);
        }
    }
    pub fn open_updates(&mut self, w: &mut Window, c: &mut Cx) {
        w.focus(&self.focus, c);
        self.updates.visible = true;
        self.updates.warning = None;
        if matches!(
            self.updates.phase,
            Phase::Idle | Phase::Current | Phase::Failed(_, None)
        ) {
            self.check_updates(c);
        }
    }
    pub fn check_updates(&mut self, c: &mut Cx) {
        if matches!(
            self.updates.phase,
            Phase::Checking | Phase::Downloading(..) | Phase::Ready(..)
        ) {
            return;
        }
        self.updates.prefs.last_attempt = now();
        self.save_updates();
        self.updates.phase = Phase::Checking;
        let task = self.runtime.spawn(desk_updater::check());
        c.spawn(async move |view, c| {
            let result = task.await.map_err(anyhow::Error::from).and_then(|r| r);
            let _ = view.update(c, |s, c| {
                s.updates.phase = match result {
                    Ok(found) => {
                        s.updates.prefs.last_success = now();
                        s.updates.prefs.checked_from = env!("CARGO_PKG_VERSION").into();
                        s.updates.prefs.known_version = found
                            .as_ref()
                            .map(|r| r.version().to_owned())
                            .unwrap_or_default();
                        s.save_updates();
                        found.map_or(Phase::Current, Phase::Available)
                    }
                    Err(e) => Phase::Failed(format!("{e:#}"), None),
                };
                c.notify();
            });
        })
        .detach();
    }
    pub fn defer_update(&mut self, skip: bool) {
        if let Phase::Available(r) = &self.updates.phase {
            let p = &mut self.updates.prefs;
            if skip {
                p.skipped = r.version().into()
            } else {
                p.later = r.version().into();
                p.remind_at = now() + DAY;
            }
            self.save_updates();
            self.updates.visible = false;
        }
    }
    pub fn download_update(&mut self, _: &mut Window, c: &mut Cx) {
        let (Phase::Available(r) | Phase::Failed(_, Some(r))) = &self.updates.phase else {
            return;
        };
        let release = r.clone();
        self.updates.warning = None;
        let download = release.clone();
        self.updates.job += 1;
        let job = self.updates.job;
        let (tx, rx) = async_channel::bounded(1);
        let task = self.runtime.spawn(async move {
            desk_updater::download(download, |n| {
                let _ = tx.try_send(n);
            })
            .await
        });
        self.updates.phase =
            Phase::Downloading(release.clone(), 0, Instant::now(), task.abort_handle());
        c.spawn(async move |view, c| {
            while let Ok(n) = rx.recv().await {
                if view
                    .update(c, |s, c| {
                        if s.updates.job == job
                            && let Phase::Downloading(_, count, ..) = &mut s.updates.phase
                        {
                            *count = n;
                            c.notify();
                        }
                    })
                    .is_err()
                {
                    return;
                }
            }
            let result = task.await.map_err(anyhow::Error::from).and_then(|r| r);
            let _ = view.update(c, |s, c| {
                if s.updates.job != job {
                    return;
                }
                s.updates.phase = match result {
                    Ok(package) => Phase::Ready(release, package),
                    Err(e) => Phase::Failed(format!("{e:#}"), Some(release)),
                };
                c.notify();
            });
        })
        .detach();
    }
    pub fn cancel_update(&mut self, _: &mut Window, _: &mut Cx) {
        if let Phase::Downloading(r, _, _, task) = &self.updates.phase {
            self.updates.job += 1;
            task.abort();
            self.updates.phase = Phase::Available(r.clone());
        }
    }
    pub fn apply_update(&mut self, _: &mut Window, c: &mut Cx) {
        let Phase::Ready(r, p) = &self.updates.phase else {
            return;
        };
        if !r.installer() {
            c.reveal_path(p.path());
            return;
        }
        // Never allow an upgrade to discard drafts, even with an explicit quit confirmation.
        if self.exit_prompt
            || self.exit_busy()
            || self
                .sessions()
                .any(|ws| ws.busy > 0 || ws.draft_count(c) > 0)
        {
            self.updates.warning = Some(tf!(
                "请保存或关闭所有草稿，并等待操作完成后再重试。",
                "Save or close all drafts and wait for pending operations before retrying."
            ));
            return;
        }
        match p.install() {
            Ok(()) => c.quit(),
            Err(e) => {
                self.updates.phase = Phase::Failed(
                    tf!(
                        "安装包校验或启动失败，请重新下载。{e}",
                        "Could not verify or start the installer. Download again. {e}"
                    ),
                    Some(r.clone()),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DAY, Preferences};
    #[test]
    fn update_policy() {
        let mut p = Preferences {
            last_attempt: DAY,
            skipped: "2.0.0".into(),
            later: "2.1.0".into(),
            remind_at: DAY,
            ..Default::default()
        };
        assert!(!p.due(2 * DAY - 1));
        assert!(p.due(2 * DAY));
        p.disabled = true;
        assert!(!p.due(3 * DAY));
        assert!(!p.show("2.0.0", 3 * DAY));
        assert!(!p.show("2.1.0", DAY - 1));
        assert!(p.show("2.1.0", DAY));
        assert!(p.show("2.2.0", 0));
    }
}
