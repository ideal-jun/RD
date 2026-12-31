use super::*;
use desk_core::i18n::tr;
use desk_core::tf;
use desk_session::{CommandRecord, ConsoleReport, Script};
use gpui_kit::base::TextSelectionHandle;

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

pub struct TerminalLine {
    pub id: usize,
    pub prompt: Option<String>,
    pub text: String,
    pub error: bool,
}

#[derive(Default)]
pub struct Transcript {
    pub lines: VecDeque<TerminalLine>,
    bytes: usize,
    next: usize,
}
impl Transcript {
    fn append(&mut self, mut prompt: Option<String>, text: &str, error: bool) {
        // A single large bulk reply must not become one huge GPUI text layout.
        for mut line in text.split('\n') {
            loop {
                let (part, rest) = line.split_at(line.floor_char_boundary(4096));
                self.next += 1;
                self.bytes += part.len();
                self.lines.push_back(TerminalLine {
                    id: self.next,
                    prompt: prompt.take(),
                    text: part.to_owned(),
                    error,
                });
                while self.lines.len() > 4096 || self.bytes > 2 * 1024 * 1024 {
                    if let Some(first) = self.lines.pop_front() {
                        self.bytes -= first.text.len();
                    }
                }
                if rest.is_empty() {
                    break;
                }
                line = rest;
            }
        }
    }
}
pub struct Console {
    pub transcript: Transcript,
    pub scroll: ListState,
    pub selection: TextSelectionHandle,
    pub interactive: bool,
    pub last: Option<ConsoleReport>,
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
        let scroll = ListState::new(0, ListAlignment::Top, px(256.));
        scroll.set_follow_mode(FollowMode::Tail);
        Self {
            transcript: Transcript::default(),
            scroll,
            selection: TextSelectionHandle::new("", cx),
            interactive: false,
            last: None,
            multi: false,
            running: None,
            expanded: false,
            script: value_editor(w, cx),
            output: value_editor(w, cx),
            result: None,
            recall: Recall::default(),
        }
    }
    pub fn clear_screen(&mut self) {
        self.transcript.lines.clear();
        self.transcript.bytes = 0;
        self.last = None;
        self.scroll.reset(0);
    }
    fn print(&mut self, prompt: Option<String>, text: &str, error: bool) {
        let old = self.scroll.item_count();
        let before = self.transcript.next;
        self.transcript.append(prompt, text, error);
        let n = self.transcript.lines.len();
        if old + self.transcript.next - before == n {
            self.scroll.splice(old..old, n - old);
        } else {
            self.scroll.reset(n);
        }
        self.scroll.scroll_to_end();
    }
    fn reply(&mut self, report: ConsoleReport) {
        self.interactive = false;
        if report.error {
            self.print(None, &format!("(error) {}", report.text), true);
        } else {
            self.print(None, &report.text, false);
        }
        self.last = Some(report);
    }
}
impl Desk {
    pub fn cli_prompt(&self) -> String {
        let Some(p) = &self.active else {
            return ">".into();
        };
        let addr = p.address.split(',').next().unwrap_or("").trim();
        let addr = addr.rsplit('@').next().unwrap_or("");
        let addr = if p.mode == Mode::Sentinel {
            &p.service
        } else {
            addr
        };
        let addr = views::preview(addr, 42);
        if p.db == 0 {
            format!("{addr}>")
        } else {
            format!("{addr}[{}]>", p.db)
        }
    }
    pub fn cli_selected(&mut self, db: u32) {
        self.console.interactive = false;
        let prompt = self.cli_prompt();
        self.console
            .print(Some(prompt), &format!("SELECT {db}"), false);
        self.console.reply(ConsoleReport {
            text: "OK".into(),
            ..Default::default()
        });
    }
    pub fn submit_script(&mut self, plan: Script, confirmed: bool, w: &mut Window, cx: &mut Cx) {
        let echo = plan.interactive_line();
        self.console.interactive = echo.is_some();
        if let Some(line) = echo {
            let prompt = self.cli_prompt();
            self.console.print(Some(prompt), line, false);
            self.fill_command(String::new(), w, cx);
        }
        self.send(Req::Script(plan, confirmed));
    }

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
        self.console.scroll.scroll_to_end();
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
            || !self.cmd.read(cx).focus_handle(cx).is_focused(w)
            || self
                .cmd
                .update(cx, |field, c| field.marked_text_range(w, c).is_some())
        {
            return;
        }
        let mods = event.keystroke.modifiers;
        if mods.control && !mods.alt && !mods.platform && !mods.shift && matches!(key, "l" | "u") {
            if key == "l" {
                self.console.clear_screen();
            } else {
                self.console.recall.reset();
                self.fill_command(String::new(), w, cx);
            }
            w.prevent_default();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if !matches!(key, "up" | "down") || mods != Modifiers::default() {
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
        if !multi && (text.trim().is_empty() || text.trim().eq_ignore_ascii_case("clear")) {
            if text.trim().is_empty() {
                let prompt = self.cli_prompt();
                self.console.print(Some(prompt), "", false);
            } else {
                self.console.clear_screen();
            }
            self.fill_command(String::new(), w, cx);
            return;
        }
        self.console.interactive = !multi;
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
            self.console.interactive = false;
            self.confirm = Some(Confirm::Console(plan))
        } else {
            self.submit_script(plan, false, w, cx);
        }
    }
    pub fn console_error(&mut self, error: String) {
        self.console.running = None;
        let report = ConsoleReport::failed(error.clone());
        if self.console.interactive {
            self.console.reply(report);
        } else {
            self.console.result = Some(report);
        }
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
        if self.console.interactive {
            self.console.reply(report);
            return;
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
    fn terminal_scrollback_bounds_memory_and_splits_utf8_safely() {
        let mut log = super::Transcript::default();
        let large = "中".repeat(3000);
        log.append(Some("test>".into()), &large, false);
        assert_eq!(log.lines.len(), 3);
        assert_eq!(log.lines[0].prompt.as_deref(), Some("test>"));
        assert!(log.lines[1].prompt.is_none());
        assert_eq!(
            log.lines
                .iter()
                .map(|l| l.text.as_str())
                .collect::<String>(),
            large
        );
        for _ in 0..300 {
            log.append(None, &large, false);
        }
        assert!(log.bytes <= 2 * 1024 * 1024);
        log.append(None, &"OK\n".repeat(5000), false);
        log.append(None, "(error) test", true);
        assert_eq!(log.lines.len(), 4096);
        assert!(log.lines.back().unwrap().error);
        assert_eq!(
            log.bytes,
            log.lines.iter().map(|l| l.text.len()).sum::<usize>()
        );
    }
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
