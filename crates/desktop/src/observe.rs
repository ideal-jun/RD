//! A watch is local to one page. Use the existing cancellable document lane,
//! but keep the editor mounted and recheck drafts when the reply arrives.
use super::*;
use desk_core::i18n::tr;
use desk_core::tf;
use std::time::Instant;

#[derive(Default)]
pub(crate) struct Watch {
    pub seconds: u64,
    last: Option<Instant>,
    changed: Option<Instant>,
    rows: Vec<bool>,
}

impl Watch {
    pub fn clear_changes(&mut self) {
        self.changed = None;
        self.rows.clear();
    }

    pub fn highlighted(&self) -> bool {
        self.changed
            .is_some_and(|at| at.elapsed() < Duration::from_secs(2))
    }

    pub fn changed_row(&self, i: usize) -> bool {
        self.highlighted() && self.rows.get(i).copied().unwrap_or(false)
    }

    fn due(&self) -> bool {
        self.seconds != 0
            && self
                .last
                .is_none_or(|time| time.elapsed() >= Duration::from_secs(self.seconds))
    }

    fn compare(&mut self, old: &Document, new: &Document) -> bool {
        // A ticking TTL or a different SCAN continuation alone is not an edit.
        let changed = old.rows != new.rows
            || old.total != new.total
            || old.ranks != new.ranks
            || old.groups != new.groups
            || old.truncated != new.truncated;
        if changed {
            let previous: HashMap<_, _> = old.rows.iter().map(|r| (&r.field, r)).collect();
            self.rows = new
                .rows
                .iter()
                .map(|r| previous.get(&r.field).copied() != Some(r) || old.ranks != new.ranks)
                .collect();
            self.changed = Some(Instant::now());
        }
        changed
    }
}

impl Page {
    pub(crate) fn watch_paused(&self, cx: &App) -> bool {
        self.new_key.is_some()
            || self.appending.is_some()
            || self.grid.is_some()
            || self.find.is_some()
            || self.inline.is_some()
            || self.preview.is_some()
            || self.dirty(cx)
            || self.doc.as_ref().is_none_or(|d| {
                let current = self.pages.applied_filter(d);
                self.mode != d.mode
                    || val(&self.filter, cx) != current
                    || (d.kind == "stream" && !val(&self.field, cx).is_empty())
            })
    }
}

impl Desk {
    pub(crate) fn cancel_observation(&mut self) {
        if self.reads.observing.take().is_some() {
            self.reads.document = None;
            self.worker.cancel_document();
        }
    }

    pub(crate) fn watch_every(&mut self, seconds: u64) {
        self.refresh_menu = false;
        self.cancel_observation();
        self.page.watch = Watch {
            seconds,
            ..Default::default()
        };
    }

    fn may_observe(&self, w: &Window, cx: &App) -> bool {
        self.tab == Tab::Data
            && self.active.is_some()
            && w.is_window_active()
            && !self.learn.visible()
            && self.pending.is_none()
            && self.confirm.is_none()
            && self.quick.is_none()
            && self.inspector.is_none()
            && self.dialog.is_none()
            && self.popup.is_none()
            && self.tools.sheet.is_none()
            && self.db_picker.is_none()
            && !self.connection_menu
            && !self.refresh_menu
            && !self.exit_prompt
            && !self.page.watch_paused(cx)
    }

    pub(crate) fn poll_page(&mut self, w: &Window, cx: &mut Cx) {
        if self.page.watch.changed.is_some() && !self.page.watch.highlighted() {
            self.page.watch.clear_changes();
            cx.notify();
        }
        if self.busy != 0 || !self.page.watch.due() || !self.may_observe(w, cx) {
            return;
        }
        let Some(doc) = &self.page.doc else { return };
        let request = Req::Get(doc.key.clone(), doc.cursor, doc.filter.clone(), doc.mode);
        let ticket = self.reads.issue(&request);
        self.page.watch.last = Some(Instant::now());
        match self.worker.send(request, ticket) {
            Ok(()) => {
                self.reads.observing = ticket;
                self.busy += 1;
            }
            Err(e) => {
                self.reads.accept(ticket);
                self.watch_every(0);
                self.fail(tf!("自动刷新已停止 · {e}", "Auto-refresh stopped · {e}"));
                cx.notify();
            }
        }
    }

    pub(crate) fn observed(&mut self, result: Result<Event>, w: &mut Window, cx: &mut Cx) {
        if self.page.watch.seconds == 0 || !self.may_observe(w, cx) {
            return;
        }
        let fresh = match result {
            Ok(Event::Doc(d)) => d,
            Err(e) => {
                self.watch_every(0);
                self.fail(tf!(
                    "自动刷新已停止，保留上次内容 · {e:#}",
                    "Refresh stopped. Showing previous data · {e:#}"
                ));
                cx.notify();
                return;
            }
            _ => return,
        };
        let page = &mut self.live.database.page;
        let Some(old) = &page.doc else { return };
        if old.key != fresh.key
            || old.cursor != fresh.cursor
            || old.filter != fresh.filter
            || old.mode != fresh.mode
        {
            return;
        }
        if old.kind != fresh.kind {
            self.watch_every(0);
            self.fail(tr("Key 类型已变化，自动刷新已停止，请手动重新读取"));
            cx.notify();
            return;
        }
        let selected = old.rows.get(page.selected);
        let index = selected
            .and_then(|r| fresh.rows.iter().position(|n| n.field == r.field))
            .unwrap_or_default();
        let update_editor = selected != fresh.rows.get(index);
        page.watch.compare(old, &fresh);
        page.expiry = Some(ExpiryClock::new(if fresh.ttl < 0 {
            fresh.ttl
        } else {
            fresh.ttl.saturating_mul(1000)
        }));
        page.doc = Some(fresh);
        if update_editor {
            self.select(index, w, cx);
        } else {
            page.selected = index;
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{Document, Watch};
    use desk_redis_client::Row;

    #[test]
    fn countdown_does_not_flash_but_content_and_rank_do() {
        let old = Document {
            rows: vec![
                Row {
                    field: "Alice".into(),
                    text: "92".into(),
                    ..Default::default()
                },
                Row {
                    field: "Bob".into(),
                    text: "70".into(),
                    ..Default::default()
                },
            ],
            ttl: 35,
            ..Default::default()
        };
        let mut new = old.clone();
        let mut watch = Watch::default();
        assert!(!watch.due());
        new.ttl -= 1;
        new.next = Some(47);
        assert!(!watch.compare(&old, &new));
        new.rows[1].text = "73".into();
        assert!(watch.compare(&old, &new));
        assert!(watch.changed_row(1));
        assert!(!watch.changed_row(0));
        new.rows.clone_from(&old.rows);
        new.ranks = Some((1, 2));
        assert!(watch.compare(&old, &new));
        watch.clear_changes();
        assert!(!watch.highlighted());
    }
}
