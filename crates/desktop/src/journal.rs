//! The view holds summaries and the active preview. Only the worker keeps full snapshots.
use super::*;
use desk_core::i18n::tr;
use desk_core::tf;
use desk_redis_client::Verification;
use desk_session::{History, JournalRow};
use desk_storage::WriteState;

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Filter {
    #[default]
    All,
    Recover,
    Unknown,
    Issues,
}
pub struct Journal {
    pub query: Field,
    pub filter: Filter,
    pub data: Option<History>,
    pub visible: Vec<usize>,
    pub selected: Option<i64>,
    pub show_text: bool,
    pub pending: bool,
    pub check: Option<Verification>,
    pub error: Option<String>,
    pub note: Option<String>,
    pub scroll: UniformListScrollHandle,
    loaded: std::time::Instant,
}
impl Journal {
    pub fn new(w: &mut Window, c: &mut Cx) -> Self {
        let query = input("", tr("搜索 Key、操作或范围"), false, w, c);
        c.subscribe(&query, |s, f, e: &InputEvent, c| {
            if s.journal.query == f && matches!(e, InputEvent::Change) {
                s.journal.filter_rows(c);
                c.notify();
            }
        })
        .detach();
        Self {
            query,
            filter: Filter::All,
            data: None,
            visible: vec![],
            selected: None,
            show_text: false,
            pending: false,
            check: None,
            error: None,
            note: None,
            scroll: UniformListScrollHandle::new(),
            loaded: std::time::Instant::now(),
        }
    }
    pub fn remaining(&self, r: &JournalRow) -> u64 {
        r.remaining.saturating_sub(self.loaded.elapsed().as_secs())
    }
    pub fn reset_pending(&mut self) {
        self.pending = false;
        self.check = None;
        self.note = None;
    }
    pub fn row(&self, id: i64) -> Option<&JournalRow> {
        self.data.as_ref()?.rows.iter().find(|r| r.receipt.id == id)
    }
    pub fn select(&mut self, id: Option<i64>) {
        if self.selected != id {
            self.selected = id;
            self.check = None;
            self.error = None;
        }
    }
    pub fn filter_rows(&mut self, c: &App) {
        self.scroll = UniformListScrollHandle::new();
        let Some(data) = &self.data else {
            return;
        };
        let q = val(&self.query, c).to_lowercase();
        self.visible = data
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| {
                let r = &row.receipt;
                let included = match self.filter {
                    Filter::All => true,
                    Filter::Recover => row.available && self.remaining(row) > 0,
                    Filter::Unknown => r.state == WriteState::Unknown,
                    Filter::Issues => matches!(r.state, WriteState::Failed | WriteState::Partial),
                };
                included
                    && (q.is_empty()
                        || r.scope.to_lowercase().contains(&q)
                        || r.operation.to_lowercase().contains(&q))
            })
            .map(|(i, _)| i)
            .collect();
        if !self
            .visible
            .iter()
            .any(|&i| Some(data.rows[i].receipt.id) == self.selected)
        {
            self.select(self.visible.first().map(|&i| data.rows[i].receipt.id));
        }
    }
}
impl Desk {
    pub fn load_history(&mut self) {
        if self.active.is_none() || self.journal.pending {
            return;
        }
        self.journal.note = None;
        self.journal_request(Req::History);
    }
    pub fn journal_request(&mut self, r: Req) {
        if self.journal.pending {
            return;
        }
        self.journal.error = None;
        self.journal.check = None;
        self.journal.show_text = false;
        if !matches!(r, Req::History) {
            self.journal.note = None;
        }
        match self.message_request(r) {
            Ok(()) => self.journal.pending = true,
            Err(e) => self.journal.error = Some(e.to_string()),
        }
    }
    pub fn history_loaded(&mut self, r: Result<History>, c: &App) {
        self.journal.pending = false;
        match r {
            Ok(history) => {
                if self
                    .journal
                    .data
                    .as_ref()
                    .and_then(|d| d.rows.first())
                    .map(|r| r.receipt.id)
                    != history.rows.first().map(|r| r.receipt.id)
                    && self.journal.error.is_none()
                {
                    self.journal.selected = None;
                }
                self.journal.data = Some(history);
                self.journal.loaded = std::time::Instant::now();
                self.journal.filter_rows(c);
            }
            Err(e) => self.journal.error = Some(format!("{e:#}")),
        }
    }
    pub fn verified(&mut self, id: i64, r: Result<Verification>) {
        self.journal.pending = false;
        if self.tab != Tab::Journal || self.journal.selected != Some(id) {
            return;
        }
        match r {
            Ok(v) => self.journal.check = Some(v),
            Err(e) => {
                self.journal.error = Some(tf!("核对失败 · {e:#}", "Verification failed · {e:#}"))
            }
        }
    }
    fn check_restore_target(&self, id: i64, c: &App) -> Result<()> {
        ensure!(!self.locked, tr("生产环境只读，请先临时解锁"));
        let v = self
            .journal
            .check
            .as_ref()
            .context(tr("请先核对写入结果"))?;
        ensure!(
            self.tab == Tab::Journal && self.journal.selected == Some(id) && v.can_restore,
            tr("请重新核对目标")
        );
        ensure!(
            !self
                .all_pages()
                .any(|p| p.key.as_ref() == Some(&v.key) && p.dirty(c)),
            tr("目标 Key 有未保存草稿，请先处理草稿")
        );
        ensure!(
            self.pending.is_none()
                && !self.journal.pending
                && !self.tools.running()
                && self.console.running.is_none(),
            tr("请先等待当前操作结束")
        );
        Ok(())
    }
    pub fn review_restore(&mut self, id: i64, w: &mut Window, c: &mut Cx) {
        if let Err(e) = self.check_restore_target(id, c) {
            self.journal.error = Some(e.to_string());
            return;
        }
        self.confirm = Some(Confirm::Restore(id));
        w.focus(&self.focus, c);
    }
    pub fn restore_record(&mut self, id: i64, c: &App) {
        if let Err(e) = self.check_restore_target(id, c) {
            self.journal.error = Some(e.to_string());
            return;
        }
        self.journal_request(Req::Restore(id, true))
    }
    pub fn restored(&mut self, r: Result<(Vec<u8>, bool)>, w: &mut Window, c: &mut Cx) {
        self.journal.pending = false;
        let result = match r {
            Ok((key, deleted)) => {
                if let Some(id) = self.page_for(&key)
                    && self.find_page(id).is_some_and(|p| !p.dirty(c))
                {
                    if deleted {
                        self.remove_deleted_key(&key, w, c);
                    } else if id == self.page.id {
                        self.send(Req::Get(key.clone(), 0, String::new(), MemberMode::Browse));
                    } else if let Some(page) = self.background.get_mut(&id) {
                        page.doc = None;
                        page.expiry = None;
                    }
                }
                self.refresh_keys();
                self.journal.selected = None;
                Ok(tf!(
                    "已恢复「{}」的操作前状态",
                    "Restored previous state of “{}”",
                    views::display_key(&key)
                ))
            }
            Err(e) => Err(tf!("恢复未完成 · {e:#}", "Restore incomplete · {e:#}")),
        };
        self.journal_request(Req::History);
        match result {
            Ok(note) => self.journal.note = Some(note),
            Err(e) => self.journal.error = Some(e),
        }
    }
}
