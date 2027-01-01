use super::*;
use desk_core::i18n::tr;

pub(super) struct Page {
    pub id: usize,
    pub key: Option<Vec<u8>>,
    pub expiry: Option<ExpiryClock>,
    // Avoid cloning the text of every background editor on each countdown tick.
    // Destructive actions always recheck dirty() directly.
    pub background_dirty: bool,
    last_used: std::time::Instant,
    pub preview: Option<Box<views::Viewer>>,
    pub hint: inspect::Hint,
    pub hash_expanded: bool,
    pub inline: Option<Field>,
    pub grid: Option<grid::Grid>,
    pub find: Option<find::Find>,
    pub edited_field: Option<String>,
    pub presentation: Option<json::Presentation>,
    pub doc: Option<Document>,
    pub selected: usize,
    pub editor: Entity<EditorState>,
    pub field: Field,
    pub filter: Field,
    pub mode: MemberMode,
    pub watch: observe::Watch,
    pub new_key: Option<create::NewKey>,
    pub appending: Option<rows::Append>,
    pub added: Option<Added>,
    pub member_scroll: UniformListScrollHandle,
    pub pages: views::PageHistory,
    pub original: String,
    pub conflict: Option<String>,
}

impl Page {
    pub fn new(id: usize, w: &mut Window, cx: &mut Cx) -> Self {
        let editor = value_editor(w, cx);
        cx.subscribe(&editor, |desk, editor, event: &InputEvent, c| {
            if matches!(event, InputEvent::Change) && desk.page.editor == editor {
                desk.page.analyze(c);
                c.notify();
            }
        })
        .detach();
        let field = input("", tr("字段或成员"), false, w, cx);
        cx.subscribe(&field, |_, _, event: &InputEvent, c| {
            if matches!(event, InputEvent::Change) {
                c.notify();
            }
        })
        .detach();
        let filter = input("", tr("筛选模式 / JSON 路径"), false, w, cx);
        cx.subscribe_in(&filter, w, |s, f, event: &InputEvent, w, c| {
            if f != &s.page.filter || s.tab != Tab::Data || s.active.is_none() {
                return;
            }
            match event {
                InputEvent::Change => c.notify(),
                InputEvent::PressEnter { .. }
                    if s.db_picker.is_none()
                        && s.tools.sheet.is_none()
                        && s.inspector.is_none() =>
                {
                    s.intent(Intent::Reload, w, c);
                    c.notify();
                }
                _ => {}
            }
        })
        .detach();
        Self {
            id,
            key: None,
            expiry: None,
            background_dirty: false,
            last_used: std::time::Instant::now(),
            preview: None,
            hint: Default::default(),
            hash_expanded: false,
            inline: None,
            grid: None,
            find: None,
            edited_field: None,
            presentation: None,
            doc: None,
            selected: 0,
            editor,
            field,
            filter,
            mode: MemberMode::Browse,
            watch: Default::default(),
            new_key: None,
            appending: None,
            added: None,
            member_scroll: UniformListScrollHandle::new(),
            pages: views::PageHistory::default(),
            original: String::new(),
            conflict: None,
        }
    }
    pub fn checks_json(&self) -> bool {
        self.presentation.is_some() || self.doc.as_ref().is_some_and(|d| d.kind == "json")
    }
    pub fn pending_json_path(&self, cx: &App) -> bool {
        self.doc
            .as_ref()
            .is_some_and(|d| d.kind == "json" && !same_json_path(&d.filter, &val(&self.filter, cx)))
    }
    pub fn analyze(&mut self, c: &App) {
        let Some(doc) = &self.doc else { return };
        self.hint = if doc.truncated || doc.kind == "zset" || doc.rows.get(self.selected).is_none()
        {
            inspect::Hint::Plain
        } else if let Some(raw) = &doc.rows[self.selected].raw {
            inspect::Hint::detect(raw, false)
        } else {
            inspect::Hint::detect(self.editor.read(c).value().as_bytes(), self.checks_json())
        };
    }
    // Use the same bytes for dirty checks, size display and writes, even
    // when the editor shows an automatically indented JSON presentation.
    pub fn with_text<T>(&self, cx: &App, read: impl FnOnce(&str) -> T) -> T {
        if let Some(field) = &self.inline {
            return read(&field.read(cx).value());
        }
        let draft = self.editor.read(cx).value();
        read(match &self.presentation {
            Some(p) => p.value(&draft),
            None => &draft,
        })
    }
    pub fn text(&self, cx: &App) -> String {
        self.with_text(cx, str::to_owned)
    }
    pub fn table_only(&self, cx: &App) -> bool {
        !self.hash_expanded
            && self.find.is_none()
            && self.doc.as_ref().is_some_and(|d| d.kind == "hash")
            && (self.inline.is_some() || !self.dirty(cx))
    }
    pub fn dirty(&self, cx: &App) -> bool {
        if let Some(g) = &self.grid {
            return g.dirty(cx);
        }
        if let Some(form) = &self.new_key {
            return form.dirty(cx);
        }
        if let Some(form) = &self.appending {
            return form.table.dirty(cx);
        }
        self.conflict.is_some()
            || self.with_text(cx, |value| value != self.original)
            || self.doc.as_ref().is_some_and(|d| {
                d.kind == "zset"
                    && d.rows
                        .get(self.selected)
                        .is_some_and(|r| r.field != val(&self.field, cx))
            })
    }
}

fn same_json_path(loaded: &str, input: &str) -> bool {
    loaded == input || (matches!(loaded, "" | ".") && matches!(input, "" | "."))
}

impl Desk {
    // IDs increase monotonically, so the visible order never changes on activation.
    // Only the foreground page can own the document request lane.
    pub fn all_pages(&self) -> impl Iterator<Item = &Page> {
        let id = self.page.id;
        self.background
            .range(..id)
            .map(|(_, p)| p)
            .chain((id != 0).then_some(&self.page))
            .chain(self.background.range(id..).map(|(_, p)| p))
    }
    pub fn find_page(&self, id: usize) -> Option<&Page> {
        if self.page.id == id {
            Some(&self.page)
        } else {
            self.background.get(&id)
        }
    }
    pub fn page_for(&self, key: &[u8]) -> Option<usize> {
        self.all_pages()
            .find(|p| p.key.as_deref() == Some(key))
            .map(|p| p.id)
    }
    pub fn page_for_mut(&mut self, key: &[u8]) -> Option<&mut Page> {
        std::iter::once(&mut self.live.database.page)
            .chain(self.live.database.background.values_mut())
            .find(|p| p.key.as_deref() == Some(key))
    }
    fn activate(&mut self, next: Page, keep: bool, w: &mut Window, cx: &mut Cx) {
        self.reads.jump_from = None;
        self.reads.observing = None;
        if self.reads.document.take().is_some() {
            self.worker.cancel_document();
        }
        w.focus(&self.focus, cx);
        let mut previous = std::mem::replace(&mut self.page, next);
        if keep && previous.id != 0 {
            previous.background_dirty = previous.dirty(cx);
            previous.last_used = std::time::Instant::now();
            self.background.insert(previous.id, previous);
        }
        self.tab_scroll
            .scroll_to_item(self.background.range(..self.page.id).count());
        self.resume_page();
        cx.notify();
    }
    fn resume_page(&mut self) {
        if self.active.is_some()
            && self.reads.document.is_none()
            && self.page.doc.is_none()
            && let Some(k) = &self.page.key
        {
            self.send(Req::Get(k.clone(), 0, String::new(), MemberMode::Browse));
        }
    }
    pub fn push_page(&mut self, w: &mut Window, cx: &mut Cx) {
        self.serial += 1;
        let next = Page::new(self.serial, w, cx);
        self.activate(next, true, w, cx);
    }
    pub fn open_key(&mut self, key: Vec<u8>, w: &mut Window, cx: &mut Cx) {
        if let Some(id) = self.page_for(&key) {
            self.switch_page(id, w, cx);
            if self.page.doc.is_some() {
                self.record(Item::Key(key));
            }
            return;
        }
        self.push_page(w, cx);
        self.send(Req::Get(key, 0, String::new(), MemberMode::Browse));
    }
    pub fn switch_page(&mut self, id: usize, w: &mut Window, cx: &mut Cx) {
        if let Some(next) = self.background.remove(&id) {
            self.activate(next, true, w, cx);
        } else if self.page.id == id {
            self.resume_page();
            self.tab_scroll
                .scroll_to_item(self.background.range(..id).count());
        }
    }
    pub fn close_page(&mut self, id: usize, w: &mut Window, cx: &mut Cx) {
        if self.page.id != id {
            self.background.remove(&id);
            return;
        }
        let next_id = self
            .background
            .values()
            .max_by_key(|p| p.last_used)
            .map(|p| p.id);
        let next = next_id
            .and_then(|i| self.background.remove(&i))
            .unwrap_or_else(|| Page::new(0, w, cx));
        self.activate(next, false, w, cx);
    }
    pub fn cycle(&mut self, back: bool, w: &mut Window, cx: &mut Cx) {
        let ids: Vec<_> = self.all_pages().map(|p| p.id).collect();
        if ids.len() < 2 {
            return;
        }
        let pos = self.background.range(..self.page.id).count();
        let step = if back { ids.len() - 1 } else { 1 };
        self.intent(Intent::Switch(ids[(pos + step) % ids.len()]), w, cx);
    }
    pub fn key_shortcut(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Cx) {
        let key = event.keystroke.key.as_str();
        if self.updates.visible && !(event.keystroke.modifiers.alt && key == "f4") {
            if key == "escape" {
                self.updates.visible = false;
                cx.notify();
            }
            cx.stop_propagation();
            w.prevent_default();
            return;
        }
        let mods = event.keystroke.modifiers;
        let primary = if cfg!(target_os = "macos") {
            mods.platform
        } else {
            mods.control
        };
        if self.top_menu.is_some() {
            if key == "escape" {
                self.top_menu = None;
                cx.stop_propagation();
                w.prevent_default();
                cx.notify();
            }
            return;
        }
        if self.learn.visible() {
            self.learning_key(event, w, cx);
            return;
        }
        if self.quick.is_some() {
            if !self.quick_key(key, w, cx) {
                return;
            }
        } else if self.refresh_menu {
            if key != "escape" {
                return;
            }
            self.refresh_menu = false;
        } else if self.db_picker.is_some() {
            if key != "escape" {
                return;
            }
            self.dismiss_databases(w, cx);
        } else if (self.connection_menu || self.tab == Tab::Home)
            && self.confirm.is_none()
            && !primary
            && !mods.shift
            && !mods.alt
            && matches!(key, "up" | "down")
            && self.step_connection(key == "up", w, cx)
        {
            // Consumed below before the input moves its caret.
        } else if self.connection_menu {
            if key != "escape" {
                return;
            }
            self.dismiss_switcher(w, cx);
        } else if self.inspector.is_some() {
            if key != "escape" {
                return;
            }
            self.inspector = None;
            w.focus(&self.focus, cx);
        } else if self.tools.sheet.is_some() {
            if key == "escape" {
                self.dismiss_sheet(w, cx);
            } else if !self.tools.running() || !primary || key != "q" {
                return;
            }
        } else if self.popup.is_some() || self.confirm.is_some() || self.dialog.is_some() {
            if key == "escape" && self.pending.is_none() {
                self.popup = None;
                self.dialog = None;
                self.confirm = None;
                w.focus(&self.focus, cx);
            } else if self.popup.is_none() && self.confirm.is_none() {
                return;
            }
        } else if key == "k" && primary && mods.shift && self.active.is_some() {
            self.open_switcher(w, cx);
        } else if key == "f1" && matches!(self.tab, Tab::Home | Tab::Console | Tab::Data) {
            self.open_learning(w, cx);
        } else if self.tab == Tab::Home
            && key == "k"
            && primary
            && (!self.profiles.is_empty() || !self.parked.is_empty())
        {
            self.connection_filter.update(cx, |f, c| {
                f.focus(w, c);
                f.set_selected_range(0..f.value().len(), c);
            });
        } else if self.tab == Tab::Home && key == "escape" {
            self.reset_connection_search(w, cx);
            w.focus(&self.focus, cx);
        } else if primary
            && ((mods.shift && matches!(key, "[" | "]")) || matches!(key, "{" | "}"))
            && !self.parked.is_empty()
        {
            self.cycle_session(matches!(key, "[" | "{"), w, cx);
        } else if self.active.is_some()
            && (self.tab == Tab::Console
                || (self.console_visible()
                    && self.cmd.focus_handle(cx).is_focused(w)
                    && !(primary && matches!(key, "p" | "t" | "w"))))
        {
            self.console_key(event, w, cx);
            return;
        } else if self.tab == Tab::Data && self.active.is_some() {
            if self.grid_key(key, primary, w, cx) || self.find_key(key, primary, mods.shift, w, cx)
            {
                cx.stop_propagation();
                w.prevent_default();
                cx.notify();
                return;
            }
            let op = match key {
                "s" if primary
                    && self.page.preview.is_none()
                    && self.page.new_key.is_none()
                    && self.page.appending.is_none()
                    && self
                        .page
                        .doc
                        .as_ref()
                        .is_some_and(|d| !matches!(d.kind.as_str(), "set" | "stream")) =>
                {
                    if self.page.dirty(cx) {
                        self.submit(Edit::Update, cx);
                    }
                    cx.stop_propagation();
                    w.prevent_default();
                    cx.notify();
                    return;
                }
                "p" if primary => {
                    self.open_quick(w, cx);
                    cx.stop_propagation();
                    w.prevent_default();
                    cx.notify();
                    return;
                }
                "k" if primary => {
                    self.shelf.section = library::Section::Keys;
                    self.pattern.update(cx, |f, c| {
                        f.focus(w, c);
                        f.set_selected_range(0..f.value().len(), c);
                    });
                    cx.stop_propagation();
                    w.prevent_default();
                    cx.notify();
                    return;
                }
                "escape" if self.page.preview.is_some() => {
                    self.page.preview = None;
                    w.focus(&self.focus, cx);
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "escape"
                    if self
                        .page
                        .inline
                        .as_ref()
                        .is_some_and(|f| f.focus_handle(cx).is_focused(w)) =>
                {
                    if self.pending.is_none() {
                        self.page.inline = None;
                        w.focus(&self.focus, cx);
                    }
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "escape" if self.tools.show_searches => {
                    self.tools.show_searches = false;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "escape" if self.tools.selecting => {
                    self.tools.clear_selection();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "f" if primary && mods.shift => {
                    self.shelf.section = library::Section::Keys;
                    self.show_filters(w, cx);
                    cx.stop_propagation();
                    w.prevent_default();
                    cx.notify();
                    return;
                }
                "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"
                    if primary && !mods.shift && !mods.alt =>
                {
                    let number = usize::from(key.as_bytes()[0] - b'0');
                    let page = if number == 9 {
                        self.all_pages().last()
                    } else {
                        self.all_pages().nth(number - 1)
                    };
                    let Some(id) = page.map(|p| p.id) else {
                        return;
                    };
                    Intent::Switch(id)
                }
                "w" if primary && self.page.id != 0 => Intent::Close(self.page.id),
                "t" if primary => Intent::New(String::new()),
                "tab" if mods.control && !self.background.is_empty() => {
                    self.cycle(mods.shift, w, cx);
                    cx.stop_propagation();
                    w.prevent_default();
                    cx.notify();
                    return;
                }
                _ => return,
            };
            self.intent(op, w, cx);
        } else {
            return;
        }
        cx.stop_propagation();
        w.prevent_default();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::same_json_path;
    #[test]
    fn only_the_loaded_json_path_is_writable() {
        assert!(same_json_path("", "."));
        assert!(same_json_path(".", ""));
        assert!(same_json_path(".a[0]", ".a[0]"));
        assert!(!same_json_path(".a[0]", ".a[1]"));
        assert!(!same_json_path(".a", ".A"));
        assert!(!same_json_path(".a", ""));
    }
}
