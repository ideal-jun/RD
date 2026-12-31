//! Every open connection owns a separate serial Redis worker, input entities,
//! request counters and tab stack. Only the visible workspace accepts input.
use super::*;
use desk_core::i18n::tr;
use desk_core::tf;

impl Workspace {
    // A first attempt only owns a form. After the first successful connection
    // the library stays loaded even if automatic reconnection fails.
    fn can_resume(&self) -> bool {
        self.target.is_some() && (self.connecting || self.active.is_some() || self.shelf.loaded)
    }
}

impl Desk {
    pub fn sessions(&self) -> impl Iterator<Item = &Workspace> {
        std::iter::once(&self.live)
            .chain(self.parked.values())
            .filter(|s| s.can_resume())
    }
    pub fn session_id(&self, id: &str) -> Option<u64> {
        self.sessions()
            .find(|s| s.target.as_ref().is_some_and(|p| p.id == id))
            .map(|s| s.uid)
    }
    pub fn route_reply(
        &mut self,
        uid: u64,
        reply: desk_session::Reply,
        w: &mut Window,
        cx: &mut Cx,
    ) {
        if uid == self.uid {
            if matches!(reply.result, Ok(Event::Lost(_))) {
                self.quick = None;
                self.refresh_menu = false;
                self.connection_menu = false;
            }
            self.receive(reply, w, cx);
            // A restored session can lose its connection after a different
            // profile was edited. Never offer the other profile for retry.
            if self.tab == Tab::Settings
                && !self.connecting
                && let Some(p) = self.target.as_ref()
                && self.settings.p.id != p.id
            {
                self.settings = form::Form::new(p.clone(), Secrets::default(), w, cx);
            }
        } else if let Some(mut origin) = self.parked.remove(&uid) {
            // No window input runs during this synchronous update. Pending
            // saves and modal workflows cannot move into the background.
            std::mem::swap(&mut origin, &mut self.live);
            self.receive(reply, w, cx);
            std::mem::swap(&mut origin, &mut self.live);
            if origin.can_resume() {
                self.parked.insert(uid, origin);
            } else if self.tab == Tab::Home && origin.err {
                self.fail(origin.status);
            }
        }
        // A disconnected worker may still have replies in the channel. Never
        // deliver them to a new workspace, even if worker epochs happen to match.
    }
    pub fn show_settings(&mut self, p: Profile, w: &mut Window, c: &mut Cx) {
        self.connection_menu = false;
        self.settings = form::Form::new(p, Secrets::default(), w, c);
        self.tab = Tab::Settings;
        self.note(tr("连接设置"));
        w.focus(&self.focus, c);
    }
    fn leave(&mut self, c: &App) -> bool {
        if self.active.as_ref().is_some_and(|p| p.production) {
            if let Some(progress) = &self.console.running {
                progress.cancel();
            }
            if let Err(e) = self.worker.send(Req::Lock(true), None) {
                self.fail(tf!(
                    "生产会话未能锁定 · {e}",
                    "Could not lock production · {e}"
                ));
                return false;
            }
            self.busy += 1;
            self.locked = true;
        }
        self.journal.check = None;
        self.page.background_dirty = self.page.dirty(c);
        // A late test result or keychain read belongs to the form we just left.
        self.reads.form = None;
        self.reads.jump_from = None;
        self.cancel_observation();
        self.completion = None;
        self.popup = None;
        self.top_menu = None;
        self.connection_menu = false;
        true
    }
    pub(super) fn can_move(&mut self) -> bool {
        if self.db_picker.is_some()
            || self.pending.is_some()
            || self.ops.closing
            || self.messages.pending
            || self.consumers.running
            || self.journal.pending
            || self.tools.sheet.is_some()
            || self.dialog.is_some()
            || self.confirm.is_some()
        {
            self.fail(tr("请先完成当前操作"));
            return false;
        }
        true
    }
    pub fn invalidate_db(&mut self, db: u32) {
        let Some(mut destination) = self.live.active.clone() else {
            return;
        };
        destination.db = db;
        for ws in self.parked.values_mut() {
            if let Some(profile) = &ws.active {
                destination.id.clone_from(&profile.id);
                if desk_storage::same_target(&destination, profile) {
                    ws.tools.stale_keys = true;
                }
            }
        }
    }
    fn restore(&mut self, w: &mut Window, c: &mut Cx) {
        self.top_menu = None;
        self.connection_menu = false;
        w.focus(&self.focus, c);
        if self.active.is_none() && !self.connecting {
            if let Some(target) = self.target.clone() {
                self.settings = form::Form::new(target, Secrets::default(), w, c);
            }
            self.tab = Tab::Settings;
        } else if self.active.is_some() {
            if self.tools.stale_keys {
                // A refresh clears selection, so let the user finish that first.
                if self.tools.selecting {
                    self.note(tr("有新复制的 Key，请刷新列表"));
                } else {
                    self.refresh_keys();
                }
            }
            if self.tab == Tab::Console {
                self.console_mode(self.console.multi, w, c);
            }
            if self.busy == 0 {
                let visible = (self.tab == Tab::Data)
                    .then(|| self.page.key.clone())
                    .flatten();
                self.send(Req::Tick(visible));
            }
            self.refresh_instance_panel();
        }
        c.notify();
    }
    pub fn activate_workspace(&mut self, uid: u64, w: &mut Window, c: &mut Cx) -> bool {
        if !self.can_move() {
            return false;
        }
        if self.uid != uid {
            let Some(next) = self.parked.remove(&uid) else {
                return false;
            };
            if !self.leave(c) {
                self.parked.insert(uid, next);
                return false;
            }
            let current = std::mem::replace(&mut self.live, next);
            if current.can_resume() {
                self.parked.insert(current.uid, current);
            }
        }
        self.restore(w, c);
        true
    }
    fn fresh(&mut self, w: &mut Window, c: &mut Cx) -> Workspace {
        self.last_id += 1;
        Workspace::new(self.last_id, &self.runtime, w, c)
    }
    pub fn start_connection(&mut self, op: Intent, w: &mut Window, c: &mut Cx) {
        let Intent::Connect(p, secrets) = op else {
            return;
        };
        if !self.can_move() {
            return;
        }
        let replacing = self.target.as_ref().is_some_and(|old| old.id == p.id);
        if replacing && self.connecting {
            self.fail(tr("连接中，请稍候"));
            return;
        }
        if !replacing && !self.leave(c) {
            return;
        }
        let next = self.fresh(w, c);
        let old = std::mem::replace(&mut self.live, next);
        if old.can_resume() {
            if replacing {
                let _ = old.worker.send(Req::Disconnect, None);
            } else {
                self.parked.insert(old.uid, old);
            }
        }
        if self.settings.p.id != p.id {
            self.settings = form::Form::new((*p).clone(), Secrets::default(), w, c);
        }
        self.target = Some((*p).clone());
        self.tab = Tab::Settings;
        self.connecting = true;
        self.locked = true;
        self.note(tf!("正在连接 {}…", "Connecting to {}…", p.name));
        w.focus(&self.focus, c);
        self.send(Req::Connect(*p, secrets));
    }
    /// Home owns no Redis target. Replies from parked sessions, including
    /// automatic reconnects, are routed back to those workspaces only.
    pub fn go_home(&mut self, w: &mut Window, c: &mut Cx) {
        if !self.can_move() || !self.leave(c) {
            return;
        }
        let from_form = self.tab == Tab::Settings && self.target.is_none();
        if self.target.is_some() {
            let home = self.fresh(w, c);
            let session = std::mem::replace(&mut self.live, home);
            if session.can_resume() {
                self.last_workspace = Some(session.uid);
                self.parked.insert(session.uid, session);
            }
        }
        self.reset_home(from_form, w, c);
    }
    fn reset_home(&mut self, from_form: bool, w: &mut Window, c: &mut Cx) {
        self.tab = Tab::Home;
        self.connections = Default::default();
        self.connection_menu = false;
        self.top_menu = None;
        self.settings = form::Form::new(Profile::local(), Secrets::default(), w, c);
        if from_form {
            self.clear_unmatched_filter(w, c);
        } else {
            set(&self.connection_filter, "", w, c);
        }
        self.note(tr("就绪"));
        w.focus(&self.focus, c);
        c.notify();
    }
    pub fn disconnect(&mut self, w: &mut Window, c: &mut Cx) {
        if !self.can_move() {
            return;
        }
        let _ = self.worker.send(Req::Disconnect, None);
        self.live = self.fresh(w, c);
        self.reset_home(false, w, c);
        self.note(tr("连接已断开"));
    }
    // Do not restore a background editor just to close it. Restoration may
    // issue reads and would move the confirmation away from the filtered list.
    pub fn disconnect_from_home(&mut self, uid: u64, confirmed: bool, w: &mut Window, c: &mut Cx) {
        if self.tab != Tab::Home || !self.can_move() {
            return;
        }
        let Some(ws) = self.parked.get(&uid) else {
            self.fail(tr("连接已关闭"));
            return;
        };
        if ws.console.running.is_some()
            || ws.tools.running()
            || ws.pending.is_some()
            || ws.ops.closing
            || ws.messages.pending
            || ws.consumers.running
            || ws.journal.pending
        {
            self.fail(tr("请先停止脚本或等待当前操作结束"));
            return;
        }
        if !confirmed && ws.draft_count(c) > 0 {
            self.confirm = Some(Confirm::DisconnectSession(uid));
            w.focus(&self.focus, c);
            return;
        }
        if let Err(e) = ws.worker.send(Req::Disconnect, None) {
            self.fail(e.to_string());
            return;
        }
        self.parked.remove(&uid);
        self.clear_unmatched_filter(w, c);
        self.note(tr("连接已断开"));
    }
}

impl Desk {
    pub fn cycle_session(&mut self, back: bool, w: &mut Window, c: &mut Cx) {
        let mut ids = self
            .sessions()
            .filter(|s| s.active.is_some())
            .map(|s| s.uid)
            .collect::<Vec<_>>();
        ids.sort_unstable();
        if let Some(uid) = next_session(&ids, self.uid, back) {
            self.activate_workspace(uid, w, c);
        }
    }
}

fn next_session(ids: &[u64], current: u64, back: bool) -> Option<u64> {
    let Some(i) = ids.iter().position(|&id| id == current) else {
        return if back { ids.last() } else { ids.first() }.copied();
    };
    let step = if back { ids.len() - 1 } else { 1 };
    Some(ids[(i + step) % ids.len()])
}

// Repeat --connect to open several independent, unsaved development sessions.
// Parse the complete command first so a bad DB never silently falls back to 0.
pub fn startup_profiles(mut args: impl Iterator<Item = String>) -> Result<Vec<Profile>> {
    let mut profiles = Vec::new();
    let mut next = args.next();
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    while let Some(flag) = next {
        if profiles.is_empty() && flag.starts_with("-psn_") {
            next = args.next();
            continue;
        }
        ensure!(
            flag == "--connect",
            tr("请使用 --connect host:port [--db N]")
        );
        let address = args.next().context(tr("缺少 Redis 地址"))?;
        next = args.next();
        let db = if next.as_deref() == Some("--db") {
            let db = args
                .next()
                .context(tr("缺少 DB 编号"))?
                .parse()
                .context(tr("DB 需要填写非负整数"))?;
            next = args.next();
            db
        } else {
            0
        };
        let n = profiles.len() + 1;
        let profile = Profile {
            id: format!("cli-{stamp}-{n}"),
            address,
            db,
            name: tf!("临时连接 {n}", "Temporary {n}"),
            ..Profile::local()
        };
        profile.validate()?;
        profiles.push(profile);
    }
    if let [single] = profiles.as_mut_slice() {
        single.name = tr("临时连接").into();
    }
    Ok(profiles)
}

#[cfg(test)]
mod tests {
    use super::{next_session, startup_profiles};
    #[test]
    fn switching_from_home_uses_first_or_last_online_session() {
        assert_eq!(next_session(&[], 4, true), None);
        let online = [2, 5, 7];
        assert_eq!(next_session(&online, 8, false), Some(2));
        assert_eq!(next_session(&online, 8, true), Some(7));
        assert_eq!(next_session(&online, 2, true), Some(7));
        assert_eq!(next_session(&online, 7, false), Some(2));
    }
    #[test]
    fn startup_keeps_database_bound_to_its_connection() {
        let parse = |s: &str| startup_profiles(s.split_whitespace().map(str::to_owned));
        let p = parse("--connect localhost:6379 --connect localhost:6379 --db 2").unwrap();
        assert_eq!(p.len(), 2);
        assert_ne!(p[0].id, p[1].id);
        assert_eq!((p[0].db, p[1].db), (0, 2));
        assert!(parse("--connect localhost:6379 --db -1").is_err());
        assert!(parse("--connect localhost:6379 --db").is_err());
        assert!(parse("--connect bad").is_err());
        assert!(parse("").unwrap().is_empty());
    }
}
