//! UI-only state for the learning screen. It sits above the workspace, so a
//! connection or database change cannot substitute a business console field.
use super::*;
use completion::Completion;
use desk_core::i18n::tr;
use desk_core::tf;
use desk_learning::{COMMANDS, Course, LABS, command};
use gpui_kit::base::TextSelectionHandle;

pub struct Terminal {
    pub input: Field,
    pub scroll: ListState,
    pub selection: TextSelectionHandle,
    completion: Option<Completion>,
    sample_undo: Option<String>,
}
pub struct Learning {
    pub course: Course,
    pub search: Field,
    pub document: &'static desk_learning::Command,
    pub filter: usize,
    pub detail: usize,
    pub groups: Vec<bool>,
    pub examples: bool,
    pub last_lab: usize,
    pub directory: ScrollHandle,
    pub article: ScrollHandle,
    pub notice: Option<&'static str>,
    pub save_failed: bool,
    prompts: Vec<Terminal>,
    back: Option<FocusHandle>,
}
impl Learning {
    pub fn new(store: Option<&Store>, w: &mut Window, cx: &mut Cx) -> Self {
        let saved = store.and_then(|db| db.learning_progress().ok());
        let save_failed = saved.is_none();
        let course = Course::new(saved.unwrap_or_default());
        let search = input("", tr("搜命令或中文用途"), false, w, cx);
        cx.subscribe_in(&search, w, |s, _, ev: &InputEvent, w, c| {
            if !s.learn.visible() {
                return;
            }
            match ev {
                InputEvent::Change => {
                    s.learn.directory.set_offset(Point::default());
                    c.notify()
                }
                InputEvent::PressEnter { .. } => {
                    let query = val(&s.learn.search, c);
                    let matches = s.learn.filtered(&query);
                    if let Some(d) = matches
                        .iter()
                        .find(|d| d.name.eq_ignore_ascii_case(query.trim()))
                        .or(matches.first())
                    {
                        s.select_doc(d, w, c);
                        c.notify();
                    }
                }
                _ => {}
            }
        })
        .detach();
        let prompts = (0..=LABS.len())
            .map(|id| {
                let input =
                    cx.new(|c| InputState::new(w, c).validate(|text, _| text.len() <= 2048));
                cx.subscribe_in(&input, w, move |s, field, ev: &InputEvent, w, c| {
                    if !s.learn.visible() || s.learn.course.active() != id {
                        return;
                    }
                    match ev {
                        InputEvent::Change => {
                            s.learn.notice = None;
                            s.learn.prompts[id].completion = None;
                            s.learn.prompts[id].sample_undo = None;
                            s.learn.prompts[id].scroll.scroll_to_end();
                            c.notify();
                        }
                        InputEvent::PressEnter { .. }
                            if field.read(c).focus_handle(c).is_focused(w)
                                && !field.update(c, |f, c| f.marked_text_range(w, c).is_some()) =>
                        {
                            s.submit_lesson(None, w, c);
                            c.notify();
                        }
                        _ => {}
                    }
                })
                .detach();
                let count = if id == 0 {
                    course.room().log().len()
                } else {
                    0
                };
                let scroll = ListState::new(count, ListAlignment::Top, px(320.));
                scroll.set_follow_mode(FollowMode::Tail);
                Terminal {
                    input,
                    scroll,
                    selection: TextSelectionHandle::new("", cx),
                    completion: None,
                    sample_undo: None,
                }
            })
            .collect();
        let mut groups = vec![false; desk_learning::GROUPS.len()];
        let document = command("ZRANGE").unwrap();
        groups[0] = true;
        groups[document.group] = true;
        Self {
            course,
            search,
            document,
            filter: 0,
            detail: 0,
            groups,
            examples: false,
            last_lab: 1,
            directory: ScrollHandle::new(),
            article: ScrollHandle::new(),
            notice: None,
            save_failed,
            prompts,
            back: None,
        }
    }
    pub fn visible(&self) -> bool {
        self.back.is_some()
    }
    pub fn terminal(&self) -> &Terminal {
        &self.prompts[self.course.active()]
    }
    fn reveal_document(&self) {
        let group = self.document.group;
        let before = COMMANDS
            .iter()
            .filter(|d| d.group < group && self.groups[d.group])
            .count();
        let position = COMMANDS
            .iter()
            .filter(|d| d.group == group)
            .position(|d| d.name == self.document.name)
            .unwrap_or(0);
        self.directory.scroll_to_item(group + 1 + before + position);
    }
    pub fn filtered(&self, query: &str) -> Vec<&'static desk_learning::Command> {
        let progress = &self.course.progress;
        COMMANDS
            .iter()
            .filter(|d| {
                d.matches(query)
                    && match self.filter {
                        1 => progress.favorites.contains(d.name),
                        2 => progress.practiced.contains(d.name),
                        _ => true,
                    }
            })
            .collect()
    }
    pub fn focus(&self, w: &mut Window, c: &mut Cx) {
        self.terminal().input.update(c, |f, c| f.focus(w, c));
    }
    fn replace_line(&self, text: &str, w: &mut Window, c: &mut Cx) {
        let prompt = self.terminal();
        prompt.input.update(c, |f, c| {
            f.set_value(text.to_string(), w, c);
            f.set_selected_range(text.len()..text.len(), c);
            f.focus(w, c);
        });
        prompt.scroll.scroll_to_end();
    }
    fn sync_log(&self, id: usize) {
        let terminal = &self.prompts[id];
        let state = &terminal.scroll;
        let n = self.course.log_len(id);
        let old = state.item_count();
        if n == old + 1 {
            state.splice(old..old, 1);
        } else {
            state.reset(n);
        }
        state.scroll_to_end();
    }
}
impl Desk {
    pub fn open_learning(&mut self, w: &mut Window, c: &mut Cx) {
        if self.learn.visible() || !self.can_move() {
            return;
        }
        // Only resolve a known verb. No command arguments or connection
        // information enter the learning session, even for F1 on a live DB.
        let doc = if self.console_visible()
            && !self.script_visible()
            && self.cmd.focus_handle(c).is_focused(w)
        {
            self.cmd
                .read(c)
                .value()
                .split_whitespace()
                .next()
                .and_then(command)
        } else {
            None
        };
        // Queue the local production guard after any in-flight script. Looking
        // up documentation must not cancel a script that has already started.
        if self.active.as_ref().is_some_and(|p| p.production) && !self.locked {
            if let Err(err) = self.worker.send(Req::Lock(true), None) {
                self.fail(tf!(
                    "生产会话未能锁定 · {err}",
                    "Failed to lock production · {err}"
                ));
                return;
            }
            self.busy += 1;
            self.locked = true;
        }
        self.learn.back = Some(w.focused(c).unwrap_or_else(|| self.focus.clone()));
        self.completion = None;
        self.top_menu = None;
        self.connection_menu = false;
        if let Some(doc) = doc {
            self.learn.filter = 0;
            set(&self.learn.search, "", w, c);
            self.learn.course.switch(0);
            self.select_doc(doc, w, c);
            self.learn.reveal_document();
        }
        self.learn.focus(w, c);
        c.notify();
    }
    pub fn close_learning(&mut self, w: &mut Window, c: &mut Cx) {
        self.learn.examples = false;
        if let Some(f) = self.learn.back.take() {
            if self.tab == Tab::Console {
                self.console_mode(self.console.multi, w, c);
            } else if self.tab == Tab::Settings {
                w.focus(&self.focus, c);
            } else {
                w.focus(&f, c)
            }
        }
    }
    pub fn select_doc(&mut self, doc: &'static desk_learning::Command, w: &mut Window, c: &mut Cx) {
        self.learn.document = doc;
        self.learn.detail = 0;
        self.learn.groups[doc.group] = true;
        self.learn.examples = false;
        self.learn.article.set_offset(Point::default());
        self.learn.focus(w, c);
    }
    pub fn switch_lesson(&mut self, id: usize, w: &mut Window, c: &mut Cx) {
        if id != 0 {
            self.learn.last_lab = id
        }
        self.learn.course.switch(id);
        self.learn.examples = false;
        self.learn.notice = None;
        self.learn.article.set_offset(Point::default());
        self.learn.focus(w, c);
    }
    pub fn save_lessons(&mut self) {
        self.learn.save_failed = self.store.as_ref().is_none_or(|store| {
            store
                .save_learning_progress(&self.learn.course.progress)
                .is_err()
        });
    }
    pub fn fill_sample(&mut self, line: &str, w: &mut Window, c: &mut Cx) {
        let l = &mut self.learn;
        l.examples = false;
        l.notice = None;
        let p = &mut l.prompts[l.course.active()];
        p.completion = None;
        let old = val(&p.input, c);
        if old != line {
            p.sample_undo = Some(old)
        }
        l.replace_line(line, w, c);
    }
    pub fn clear_lesson(&mut self, w: &mut Window, c: &mut Cx) {
        let l = &mut self.learn;
        l.course.room_mut().clear();
        l.sync_log(l.course.active());
        l.focus(w, c);
    }
    // Button actions preserve the typed draft. Ordinary submissions clear
    // only the prompt that actually issued the command.
    pub fn submit_lesson(&mut self, action: Option<&str>, w: &mut Window, c: &mut Cx) {
        let l = &mut self.learn;
        let id = l.course.active();
        l.notice = None;
        l.examples = false;
        let p = &mut l.prompts[id];
        let before = l.course.progress.clone();
        let raw = val(&p.input, c);
        let answer = l.course.submit(action.unwrap_or(&raw));
        let target = l.course.active();
        if action.is_none() {
            p.completion = None;
            p.sample_undo = None;
            set(&p.input, "", w, c);
        }
        l.sync_log(id);
        if before != l.course.progress {
            self.save_lessons();
        }
        if id != target {
            self.switch_lesson(target, w, c);
        }
        if let Some(answer) = answer {
            self.fill_sample(answer, w, c);
        }
        self.learn.focus(w, c);
    }
    pub fn lesson_completion(&mut self, reverse: bool, w: &mut Window, c: &mut Cx) {
        let l = &mut self.learn;
        let p = &mut l.prompts[l.course.active()];
        if !p.input.read(c).focus_handle(c).is_focused(w)
            || p.input
                .update(c, |f, c| f.marked_text_range(w, c).is_some())
        {
            return;
        }
        let field = p.input.read(c);
        let current = field.value();
        let selected = field.selected_range();
        if !selected.is_empty() || selected.end != current.len() {
            return;
        }
        let edit = if let Some(cycle) = &mut p.completion
            && cycle.current(&current, selected)
            && cycle.choices.len() > 1
        {
            cycle.step(reverse)
        } else {
            let Some(mut cycle) = Completion::for_prompt(&current, l.course.choices(&current))
            else {
                return;
            };
            let edit = cycle.choose(if reverse { cycle.choices.len() - 1 } else { 0 });
            p.completion = Some(cycle);
            edit
        };
        let mut text = current.to_string();
        text.replace_range(edit.0, &edit.1);
        if text.len() <= 2048 {
            l.replace_line(&text, w, c)
        }
        c.notify();
    }
    pub fn learning_key(&mut self, ev: &KeyDownEvent, w: &mut Window, c: &mut Cx) {
        let key = ev.keystroke.key.as_str();
        let mods = ev.keystroke.modifiers;
        let primary = if cfg!(target_os = "macos") {
            mods.platform
        } else {
            mods.control
        };
        let l = &mut self.learn;
        let id = l.course.active();
        let search = l.search.read(c).focus_handle(c).is_focused(w);
        let focused = if search {
            &l.search
        } else {
            &l.prompts[id].input
        };
        if focused.update(c, |f, c| f.marked_text_range(w, c).is_some()) {
            return;
        }
        if key == "escape" && l.examples {
            l.examples = false;
            l.focus(w, c);
        } else if key == "f1" {
            self.close_learning(w, c);
        } else if key == "k" && primary {
            self.switch_lesson(0, w, c);
            self.learn.search.update(c, |f, c| {
                f.focus(w, c);
                f.set_selected_range(0..f.value().len(), c);
            });
        } else if search {
            if key != "escape" {
                return;
            }
            set(&l.search, "", w, c);
            l.directory.set_offset(Point::default());
            l.focus(w, c);
        } else if l.terminal().input.read(c).focus_handle(c).is_focused(w) {
            let current = val(&l.terminal().input, c);
            match key {
                "l" if mods.control => self.clear_lesson(w, c),
                "c" if mods.control
                    && l.terminal().input.read(c).selected_range().is_empty()
                    && l.terminal().selection.snapshot(c).is_none() =>
                {
                    l.course.room_mut().stop_recall();
                    l.prompts[id].completion = None;
                    l.prompts[id].sample_undo = None;
                    l.replace_line("", w, c)
                }
                "escape" => {
                    if let Some(cycle) = l.prompts[id].completion.take()
                        && cycle.current(&current, l.terminal().input.read(c).selected_range())
                    {
                        let (range, text) = cycle.cancel();
                        let mut draft = current;
                        draft.replace_range(range, &text);
                        l.replace_line(&draft, w, c);
                    } else if let Some(old) = l.prompts[id].sample_undo.take() {
                        l.replace_line(&old, w, c)
                    } else {
                        return;
                    }
                }
                "up" | "down" if mods == Modifiers::default() => {
                    if let Some(text) = l.course.room_mut().recall(key == "up", &current) {
                        l.prompts[id].completion = None;
                        l.prompts[id].sample_undo = None;
                        l.replace_line(&text, w, c);
                    }
                }
                _ => return,
            }
        } else {
            return;
        }
        w.prevent_default();
        c.stop_propagation();
        c.notify();
    }
}
