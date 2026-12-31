use super::*;
use desk_core::i18n::tr;
use desk_core::tf;
use desk_session::{CommandRecord, ConsoleReport, Script};

#[derive(Default)]
pub struct Recall {
    pub items: VecDeque<CommandRecord>,
    pos: Option<usize>,
    draft: String,
}
impl Recall {
    fn push(&mut self, record: CommandRecord) {
        self.reset();
        if self.items.front().is_some_and(|r| r.line == record.line) {
            self.items.pop_front();
        }
        self.items.push_front(record);
        self.items.truncate(50);
    }
    pub fn reset(&mut self) {
        self.pos = None;
        self.draft.clear();
    }
    fn step(&mut self, up: bool, now: String) -> Option<String> {
        if self.items.is_empty() {
            return None;
        }
        if let Some(pos) = self.pos
            && now != self.items[pos].line
        {
            self.reset();
        }
        self.pos = match (self.pos, up) {
            (None, false) => return None,
            (None, true) => {
                self.draft = now;
                Some(0)
            }
            (Some(i), true) => Some((i + 1).min(self.items.len() - 1)),
            (Some(i), false) => i.checked_sub(1),
        };
        Some(match self.pos {
            Some(i) => self.items[i].line.clone(),
            None => std::mem::take(&mut self.draft),
        })
    }
}
pub struct Console {
    pub multi: bool,
    pub running: Option<std::sync::Arc<desk_session::ScriptProgress>>,
    pub expanded: bool,
    pub script: Entity<EditorState>,
    pub output: Entity<EditorState>,
    pub result: Option<ConsoleReport>,
    pub recall: Recall,
}
impl Console {
    pub fn new(w: &mut Window, cx: &mut Cx) -> Self {
        Self {
            multi: false,
            running: None,
            expanded: true,
            script: value_editor(w, cx),
            output: value_editor(w, cx),
            result: None,
            recall: Recall::default(),
        }
    }
}
impl Desk {
    pub fn script_visible(&self) -> bool {
        self.tab == Tab::Console && self.console.multi
    }
    pub fn console_visible(&self) -> bool {
        self.tab == Tab::Console || (self.tab == Tab::Data && self.dock == Some(Dock::Console))
    }
    pub fn console_mode(&mut self, multi: bool, w: &mut Window, cx: &mut Cx) {
        self.console.multi = multi;
        self.completion = None;
        if multi {
            self.console.script.update(cx, |e, c| e.focus(w, c));
        } else {
            self.cmd.update(cx, |e, c| e.focus(w, c));
        }
    }
    pub fn fill_command(&mut self, line: String, w: &mut Window, cx: &mut Cx) {
        self.completion = None;
        self.console.multi = false;
        let end = line.len();
        self.cmd.update(cx, |field, c| {
            field.set_value(line, w, c);
            field.set_selected_range(end..end, c);
            field.focus(w, c);
        });
    }
    pub fn console_key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Cx) {
        let key = event.keystroke.key.as_str();
        if self.script_visible()
            || !matches!(key, "up" | "down")
            || event.keystroke.modifiers != Modifiers::default()
            || !self.cmd.read(cx).focus_handle(cx).is_focused(w)
            || self
                .cmd
                .update(cx, |field, c| field.marked_text_range(w, c).is_some())
        {
            return;
        }
        let Some(line) = self
            .live
            .database
            .console
            .recall
            .step(key == "up", val(&self.live.database.cmd, cx))
        else {
            return;
        };
        self.fill_command(line, w, cx);
        w.prevent_default();
        cx.stop_propagation();
        cx.notify();
    }
    pub fn execute(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.learn.visible()
            || self.confirm.is_some()
            || self.db_picker.is_some()
            || !self.console_visible()
            || self.console.running.is_some()
            || self.active.is_none()
        {
            return;
        }
        self.completion = None;
        self.console.recall.reset();
        let multi = self.script_visible();
        let text = if multi {
            self.console.script.read(cx).value().to_string()
        } else {
            val(&self.cmd, cx)
        };
        let plan = match Script::parse(&text, multi) {
            Ok(plan) => plan,
            Err(e) => return self.console_error(format!("{e:#}")),
        };
        if let Some(index) = plan.database_target() {
            match key_ops::database(index) {
                Ok(db) => self.select_from_console(db, w, cx),
                Err(e) => self.console_error(e.to_string()),
            }
        } else if self.locked && plan.risk() != Risk::Read {
            self.console_error(tr("只读会话禁止写入或执行未识别命令，未执行任何命令").into())
        } else if plan.risk() == Risk::Confirm {
            self.confirm = Some(Confirm::Console(plan))
        } else {
            self.send(Req::Script(plan, false));
        }
    }
    pub fn console_error(&mut self, error: String) {
        self.console.running = None;
        self.console.result = Some(ConsoleReport::failed(error.clone()));
        self.fail(error);
    }
    pub fn finish_command(&mut self, mut report: ConsoleReport, w: &mut Window, cx: &mut Cx) {
        self.console.running = None;
        let mut changed = false;
        for record in report.records.drain(..) {
            if record.ok
                && let Some(query) = library::query(&record.line)
            {
                self.shelf.library.visit(query);
                changed = true;
            }
            self.console.recall.push(record);
        }
        if changed {
            self.persist_library();
        }
        if report.error {
            self.fail(tf!(
                "执行已停止 · 成功 {} 条",
                "Stopped · {} succeeded",
                report.completed
            ));
        } else {
            self.note(tf!(
                "执行完成 · {} 条",
                "Done · {} commands",
                report.completed
            ));
        }
        self.console.output.update(cx, |editor, c| {
            editor.set_value(report.text.clone(), w, c);
            editor.set_selected_range(0..0, c);
        });
        self.console.result = Some(report);
    }
}
#[cfg(test)]
mod tests {
    use super::{CommandRecord, Duration, Recall};
    #[test]
    fn recall_restores_unsent_draft_and_resets_on_change() {
        let mut r = Recall::default();
        for n in 0..55 {
            r.push(CommandRecord {
                line: format!("GET {n}"),
                ok: true,
                elapsed: Duration::ZERO,
            });
        }
        assert_eq!(r.items.len(), 50);
        assert_eq!(r.step(true, "draft".into()).unwrap(), "GET 54");
        assert_eq!(r.step(true, "GET 54".into()).unwrap(), "GET 53");
        assert_eq!(r.step(false, "GET 53".into()).unwrap(), "GET 54");
        assert_eq!(r.step(false, "GET 54".into()).unwrap(), "draft");
        assert_eq!(r.step(true, "new".into()).unwrap(), "GET 54");
        assert_eq!(r.step(false, "edited".into()), None);
    }
}
