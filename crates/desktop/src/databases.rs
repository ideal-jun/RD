//! One authenticated connection and one acknowledged DB at a time. Keep editor
//! state in memory per DB, never let a pending SELECT change the UI early.
use super::*;
use desk_core::i18n::tr;
use desk_core::tf;
use desk_redis_client::Databases;

use std::collections::BTreeSet;

pub struct Picker {
    pub input: Field,
    pub scroll: UniformListScrollHandle,
    pub options: Options,
    pub pending: Option<u32>,
    pub error: Option<String>,
    from_console: bool,
}

/// No guessed range when CONFIG is denied. Manual jump always remains available.
#[derive(Default)]
pub enum Options {
    #[default]
    Loading,
    Range(u32),
    Known(Vec<u32>),
}

impl Options {
    fn from_server(limit: Option<u32>, current: u32, ids: impl Iterator<Item = u32>) -> Self {
        if let Some(n) = limit.filter(|n| *n > current) {
            return Self::Range(n);
        }
        let mut known = BTreeSet::from([current]);
        known.extend(ids);
        Self::Known(known.into_iter().collect())
    }
    pub fn len(&self) -> usize {
        match self {
            Self::Loading => 0,
            Self::Range(n) => *n as usize,
            Self::Known(ids) => ids.len(),
        }
    }
    pub fn at(&self, i: usize) -> Option<u32> {
        match self {
            Self::Loading => None,
            Self::Range(n) => (i < *n as usize).then_some(i as u32),
            Self::Known(ids) => ids.get(i).copied(),
        }
    }
    pub fn validate(&self, db: u32) -> Result<()> {
        if let Self::Range(n) = self {
            ensure!(
                db < *n,
                tf!(
                    "DB 编号范围为 0 至 {}",
                    "DB must be between 0 and {}",
                    n - 1
                )
            );
        }
        Ok(())
    }
}

impl DatabaseView {
    pub fn has_drafts(&self) -> bool {
        self.page.background_dirty || self.background.values().any(|p| p.background_dirty)
    }
}

impl Workspace {
    pub fn db_dirty(&self, db: u32, foreground: u64, cx: &App) -> bool {
        if self.active.as_ref().is_some_and(|a| a.db == db) {
            if self.uid == foreground {
                self.page.dirty(cx) || self.background.values().any(|p| p.background_dirty)
            } else {
                self.database.has_drafts()
            }
        } else {
            self.other_dbs
                .get(&db)
                .is_some_and(DatabaseView::has_drafts)
        }
    }
    pub fn draft_count(&self, cx: &App) -> usize {
        std::iter::once(&self.database)
            .chain(self.other_dbs.values())
            .flat_map(|v| std::iter::once(&v.page).chain(v.background.values()))
            .filter(|p| p.id != 0 && p.dirty(cx))
            .count()
    }
}

impl Desk {
    pub fn open_databases(&mut self, w: &mut Window, c: &mut Cx) {
        self.begin_db_switch(None, w, c);
    }
    pub fn select_from_console(&mut self, db: u32, w: &mut Window, c: &mut Cx) {
        if self.active.as_ref().is_some_and(|p| p.db == db) {
            set(&self.cmd, "", w, c);
            self.console.result = None;
            self.note(tf!("当前已是 DB {db}", "Already in DB {db}"));
            return;
        }
        self.begin_db_switch(Some(db), w, c);
    }
    fn begin_db_switch(&mut self, target: Option<u32>, w: &mut Window, c: &mut Cx) {
        if !self.can_move() {
            return;
        }
        let Some(p) = &self.active else { return };
        let blocked = if p.mode == Mode::Cluster {
            Some(tr("Cluster 仅支持 DB 0"))
        } else if self.analysis.progress.is_some() {
            Some(tr("请先停止大 Key 检测或等待检测完成"))
        } else if self.console.running.is_some() {
            Some(tr("请先停止脚本或等待当前命令结束"))
        } else {
            None
        };
        if let Some(reason) = blocked {
            if target.is_some() {
                self.console_error(reason.into());
            } else {
                self.fail(reason);
            }
            return;
        }
        self.completion = None;
        self.tools.show_searches = false;
        let text = target.map(|db| db.to_string()).unwrap_or_default();
        let field = input(&text, tr("输入 DB 编号"), false, w, c);
        c.subscribe_in(&field, w, |desk, field, event: &InputEvent, w, c| {
            let Some(picker) = desk.db_picker.as_mut() else {
                return;
            };
            if field != &picker.input || picker.pending.is_some() {
                return;
            }
            match event {
                InputEvent::PressEnter { .. } => desk.jump_to_database(w, c),
                InputEvent::Change => picker.error = None,
                _ => return,
            }
            c.notify();
        })
        .detach();
        self.db_picker = Some(Picker {
            input: field.clone(),
            scroll: UniformListScrollHandle::new(),
            options: Options::Loading,
            pending: None,
            error: None,
            from_console: target.is_some(),
        });
        if let Some(db) = target {
            // The server validates manual jumps even when CONFIG is unavailable.
            self.choose_database(db, w, c);
            return;
        }
        field.update(c, |f, c| f.focus(w, c));
        if let Err(e) = self.worker.send(Req::Databases, None) {
            self.db_picker = None;
            self.fail(e.to_string());
            w.focus(&self.focus, c);
        } else {
            self.busy += 1;
        }
    }
    pub fn receive_databases(&mut self, list: Databases) {
        if list.keys.is_some() {
            self.db_counts = list.keys;
        }
        let Some(current) = self.active.as_ref().map(|a| a.db) else {
            return;
        };
        let ws = &mut self.live;
        if let Some(picker) = &mut ws.db_picker {
            picker.options = Options::from_server(
                list.limit,
                current,
                ws.db_counts
                    .iter()
                    .flat_map(|m| m.keys().copied())
                    .chain(ws.other_dbs.keys().copied()),
            );
            let selected = match &picker.options {
                Options::Range(_) => current as usize,
                Options::Known(ids) => ids.binary_search(&current).unwrap_or(0),
                Options::Loading => return,
            };
            picker
                .scroll
                .scroll_to_item(selected, ScrollStrategy::Center);
        }
    }
    pub fn dismiss_databases(&mut self, w: &mut Window, c: &mut Cx) {
        if self.db_picker.as_ref().is_some_and(|p| p.pending.is_none()) {
            self.db_picker = None;
            w.focus(&self.focus, c);
        }
    }
    pub fn jump_to_database(&mut self, w: &mut Window, c: &mut Cx) {
        let Some(picker) = self.db_picker.as_mut() else {
            return;
        };
        match key_ops::database(&val(&picker.input, c)) {
            Ok(db) => self.choose_database(db, w, c),
            Err(e) => picker.error = Some(e.to_string()),
        }
    }
    pub fn choose_database(&mut self, db: u32, w: &mut Window, c: &mut Cx) {
        let Some(p) = &self.active else { return };
        if db == p.db {
            self.dismiss_databases(w, c);
            return;
        }
        let Some(picker) = self.live.db_picker.as_mut() else {
            return;
        };
        if picker.pending.is_some() {
            return;
        }
        if let Err(e) = picker.options.validate(db) {
            picker.error = Some(e.to_string());
            return;
        }
        match self.live.worker.send(Req::SelectDb(db), None) {
            Ok(()) => {
                picker.pending = Some(db);
                picker.error = None;
                self.busy += 1;
                w.focus(&self.focus, c);
            }
            Err(e) => {
                let from_console = picker.from_console;
                self.db_picker = None;
                if from_console {
                    self.console_error(e.to_string());
                } else {
                    self.fail(e.to_string());
                }
            }
        }
    }
    pub fn finish_db_switch(&mut self, result: Result<u32>, w: &mut Window, c: &mut Cx) {
        let from_console = self.db_picker.as_ref().is_some_and(|p| p.from_console);
        let db = match result {
            Ok(db) => db,
            Err(e) if from_console => {
                self.db_picker = None;
                self.console_error(e.to_string());
                self.console_mode(false, w, c);
                return;
            }
            Err(e) => {
                if let Some(picker) = &mut self.db_picker {
                    picker.pending = None;
                    picker.error = Some(e.to_string());
                    picker.input.update(c, |f, c| f.focus(w, c));
                }
                self.fail(e.to_string());
                return;
            }
        };
        self.db_picker = None;
        if from_console {
            // Consume SELECT only in the source DB. The destination may already
            // have its own draft and last result.
            set(&self.cmd, "", w, c);
            if self.console.result.as_ref().is_some_and(|r| r.error) {
                self.console.result = None;
            }
        }
        let Some(active) = &mut self.active else {
            return;
        };
        let previous = std::mem::replace(&mut active.db, db);
        self.locked = active.production;
        // Requests on the serial lane preceding SELECT have all completed.
        // Never carry a scan cursor or selection across a DB boundary.
        self.journal.check = None;
        self.page.background_dirty = self.page.dirty(c);
        self.keys.release_results();
        self.tools.clear_selection();
        let next = self
            .other_dbs
            .remove(&db)
            .unwrap_or_else(|| DatabaseView::new(self.uid, w, c));
        // A report can contain 100k rows. Keep at most one inactive report
        // per connection, while retaining the input fields of every DB.
        if self.analysis.report.is_some() {
            for view in self.other_dbs.values_mut() {
                view.analysis.discard_report();
            }
        }
        let old = std::mem::replace(&mut self.live.database, next);
        self.other_dbs.insert(previous, old);
        self.reads.document = None;
        self.reads.stats = None;
        self.reads.scan = None;
        self.key_scroll = UniformListScrollHandle::new();
        self.completion = None;
        if !self.shelf.loaded {
            self.load_library();
        }
        w.focus(&self.focus, c);
        if from_console && self.tab == Tab::Data {
            self.dock = Some(Dock::Console);
            self.console_mode(false, w, c);
        } else if self.tab == Tab::Console {
            self.console_mode(self.console.multi, w, c);
        }
        self.refresh_instance_panel();
        self.note(tf!("已切换到 DB {db}", "Switched to DB {db}"));
        self.refresh_keys();
        self.send(Req::Tick(self.page.key.clone()));
    }
}

#[cfg(test)]
mod tests {
    use super::Options;
    #[test]
    fn only_advertised_databases_are_offered_but_manual_jump_survives() {
        let denied = Options::from_server(None, 24, [3, 70, 3].into_iter());
        assert_eq!(denied.len(), 3);
        assert_eq!(denied.at(1), Some(24));
        assert_eq!(denied.at(3), None);
        assert!(denied.validate(201).is_ok());
        let list = Options::from_server(Some(16), 2, std::iter::empty());
        assert_eq!(list.len(), 16);
        assert_eq!(list.at(15), Some(15));
        assert!(list.validate(16).is_err());
        let large = Options::from_server(Some(65536), 2, std::iter::empty());
        assert_eq!(large.at(32768), Some(32768));
    }
    #[test]
    fn known_dbs_include_the_current_db_when_no_counts_are_available() {
        let known = Options::from_server(None, 6, std::iter::empty());
        assert_eq!(known.len(), 1);
        assert_eq!(known.at(0), Some(6));
        assert!(known.validate(31).is_ok());
    }
}
