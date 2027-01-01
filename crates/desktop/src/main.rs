#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
use anyhow::{Context as _, Result, ensure};
use desk_core::i18n::tr;
use desk_core::tf;
use desk_core::{APP_NAME, Mode, Profile, Risk, Secrets};
use desk_redis_client::{
    Action as Edit, Added, Change, Document, InsertAt, MemberMode, Metrics, Saved, Scan, SlowEntry,
    TYPES,
};
use desk_session::{Event, Request as Req, Script, Worker};
use gpui_kit::{
    component::{
        Theme, ThemeMode,
        input::{Editor, EditorState, Input, InputEvent, InputState},
    },
    prelude::*,
    *,
};
use std::{
    collections::{HashMap, VecDeque},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
mod completion;
mod consumers;
mod databases;
mod journal;
mod language;
mod learning;
mod library;
mod messages;
mod operations;
mod palette;
mod workspace;
use desk_storage::{Item, Library, ProfileState, Store};
use library::Shelf;
mod console;
mod create;
mod find;
mod form;
mod grid;
mod inspect;
mod json;
mod key_ops;
mod key_tree;
mod management;
mod observe;
mod rows;
mod tabs;
mod update;
mod views;
use desk_redis_client::Expiry;
use key_ops::{ExpiryClock, KeyDialog, Popup, PopupKind};
use tabs::Page;

gpui_kit::actions!(redis_desk, [Quit]);
fn main() {
    let rt = tokio::runtime::Runtime::new().expect("Tokio");
    let runtime = rt.handle().clone();
    gpui_kit::application()
        .with_assets(assets::AllAssets)
        .run(move |cx| {
            cx.set_app_identity("dev.redisdesk.desktop", APP_NAME);
            gpui_kit::init(cx);
            Theme::change(ThemeMode::Dark, None, cx);
            views::apply_theme(cx);
            cx.bind_keys([KeyBinding::new(
                if cfg!(target_os = "macos") {
                    "cmd-q"
                } else {
                    "ctrl-q"
                },
                Quit,
                None,
            )]);

            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
            let bounds = Bounds::centered(None, size(px(1216.), px(774.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(940.), px(610.))),
                #[cfg(target_os = "linux")]
                app_id: Some("redis-desk".into()),
                #[cfg(target_os = "linux")]
                icon: Some(std::sync::Arc::new(
                    image::load_from_memory(views::APP_ICON)
                        .unwrap_or_else(|e| panic!("{}: {e}", tr("无法加载 RD 图标")))
                        .into_rgba8(),
                )),
                titlebar: Some(TitlebarOptions {
                    title: Some(APP_NAME.into()),
                    traffic_light_position: Some(point(px(10.), px(17.))),
                    appears_transparent: true,
                }),
                ..gpui_kit::component::TitleBar::window_options()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                window.activate_window();
                cx.new(|cx| Desk::new(runtime, window, cx))
            })
            .unwrap_or_else(|e| panic!("{}: {e}", tr("无法打开 RD")));
            cx.activate(true);
        });
    rt.shutdown_timeout(Duration::from_secs(1));
}
type Cx<'a> = Context<'a, Desk>;
type Field = Entity<InputState>;
fn input(s: &str, placeholder: &str, mask: bool, w: &mut Window, cx: &mut App) -> Field {
    cx.new(|cx| {
        language::watch_hint!(cx, w, InputState);
        InputState::new(w, cx)
            .placeholder(placeholder.to_string())
            .masked(mask)
            .default_value(s.to_string())
    })
}
fn set(input: &Field, s: impl Into<String>, w: &mut Window, cx: &mut App) {
    input.update(cx, |field, cx| field.set_value(s.into(), w, cx));
}
fn val(input: &Field, cx: &App) -> String {
    input.read(cx).value().to_string()
}
fn value_editor(w: &mut Window, cx: &mut Cx) -> Entity<EditorState> {
    let editor = cx.new(|cx| {
        language::watch_hint!(cx, w, EditorState);
        let mut editor = EditorState::new(w, cx)
            .replaceable(true)
            .searchable(false)
            .folding(true)
            .line_number(true)
            .soft_wrap(true);
        editor.set_highlighter_factory(
            std::rc::Rc::new(|language| {
                if language == "json" {
                    Some(Box::new(json::Colors::default()))
                } else {
                    None
                }
            }),
            cx,
        );
        editor
    });
    cx.subscribe(&editor, |_, _, event: &InputEvent, cx| {
        if matches!(event, InputEvent::Change) {
            cx.notify()
        }
    })
    .detach();
    editor
}
#[derive(PartialEq, Clone, Copy)]
enum Dock {
    Console,
    Journal,
}
#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Home,
    Data,
    Console,
    Messages,
    Journal,
    Monitor,
    Operations,
    Slow,
    Settings,
}
#[derive(Clone)]
enum Confirm {
    Unlock,
    Remove(Profile),
    DisconnectSession(u64),
    ClearHistory,
    ClearReceipts,
    Restore(i64),
    Client(desk_redis_client::Peer),
    Save(Change),
    Console(Script),
    Publish(desk_redis_client::Publication),
    Settle(desk_redis_client::StreamChange),
    Discard(Box<Intent>),
}
#[derive(Clone)]
enum Intent {
    Open(Vec<u8>, u64, String, MemberMode),
    Refresh,
    RevertValue,
    Connect(Box<Profile>, Option<Secrets>),
    Key(Vec<u8>),
    Switch(usize),
    Close(usize),
    New(String),
    CancelCreate,
    SelectRow(usize),
    Reload,
    Disconnect,
    Append(InsertAt),
    CancelAppend,
    CloseGrid,
}
// Each lane takes only its last requested result, including errors.
#[derive(Default)]
struct Reads {
    sequence: u64,
    document: Option<u64>,
    observing: Option<u64>,
    jump_from: Option<usize>,
    scan: Option<u64>,
    stats: Option<u64>,
    form: Option<u64>,
    reading_credentials: bool,
}
impl Reads {
    fn loading_credentials(&self) -> bool {
        self.form.is_some() && self.reading_credentials
    }
    fn issue(&mut self, req: &Req) -> Option<u64> {
        let lane = match req {
            Req::Get(..) => {
                self.observing = None;
                &mut self.document
            }
            Req::KeyStats(..) => &mut self.stats,
            Req::Scan(..) | Req::Lookup(..) => {
                self.stats = None;
                self.jump_from = None;
                &mut self.scan
            }
            Req::Test(..) | Req::Edit(..) => {
                self.reading_credentials = matches!(req, Req::Edit(..));
                &mut self.form
            }
            _ => return None,
        };
        self.sequence += 1;
        *lane = Some(self.sequence);
        *lane
    }
    fn accept(&mut self, ticket: Option<u64>) -> bool {
        if ticket.is_none() {
            return true;
        }
        for lane in [
            &mut self.stats,
            &mut self.document,
            &mut self.scan,
            &mut self.form,
        ] {
            if *lane == ticket {
                *lane = None;
                return true;
            }
        }
        false
    }
}

enum CatalogChange {
    Save(String),
    Remove(String),
}

struct Desk {
    updates: update::Updates,
    runtime: tokio::runtime::Handle,
    live: Workspace,
    parked: std::collections::BTreeMap<u64, Workspace>,
    last_id: u64,
    learn: learning::Learning,
    store: Option<Store>,
    states: HashMap<String, ProfileState>,
    theme: palette::Choice,
    top_menu: Option<views::TopMenu>,
    last_workspace: Option<u64>,
    nav_anchors: views::NavAnchors,
    quick: Option<views::QuickOpen>,
    refresh_menu: bool,
    storage_error: Option<String>,
    profiles: Vec<Profile>,
    connection_menu: bool,
    connection_filter: Field,
    connections: views::ConnectionList,
    widths: views::PanelWidths,
    settings: form::Form,
    catalog: Worker,
    catalog_pending: Option<CatalogChange>,
    exit_prompt: bool,
    focus: FocusHandle,
}
struct Workspace {
    uid: u64,
    target: Option<Profile>,
    connecting: bool,
    reads: Reads,
    worker: Worker,
    active: Option<Profile>,
    locked: bool,
    busy: usize,
    tab: Tab,
    status: String,
    err: bool,
    confirm: Option<Confirm>,
    pending: Option<Change>,
    completion: Option<completion::Completion>,
    expanded_server: Option<String>,
    history: HashMap<String, VecDeque<Metrics>>,
    logs: Vec<SlowEntry>,
    logs_loading: bool,
    ops: operations::Operations,
    messages: messages::Messages,
    warning: String,
    next: Option<Scan>,
    inspector: Option<views::Inspector>,
    serial: usize,
    popup: Option<Popup>,
    dialog: Option<KeyDialog>,
    database: DatabaseView,
    other_dbs: std::collections::BTreeMap<u32, DatabaseView>,
    db_picker: Option<databases::Picker>,
    db_counts: Option<std::collections::BTreeMap<u32, u64>>,
}
// No additional worker, tunnel or Redis connection is held for an inactive DB.
struct DatabaseView {
    shelf: Shelf,
    key_scroll: UniformListScrollHandle,
    pattern: Field,
    search: key_ops::KeySearch,
    keys: key_tree::Browser,
    tools: management::DataTools,
    dock: Option<Dock>,
    cmd: Field,
    console: console::Console,
    consumers: consumers::Consumers,
    journal: journal::Journal,
    analysis: operations::Analysis,
    pinned: Option<inspect::Source>,
    page: Page,
    background: std::collections::BTreeMap<usize, Page>,
    tab_scroll: ScrollHandle,
}
impl std::ops::Deref for Workspace {
    type Target = DatabaseView;
    fn deref(&self) -> &DatabaseView {
        &self.database
    }
}
impl std::ops::DerefMut for Workspace {
    fn deref_mut(&mut self) -> &mut DatabaseView {
        &mut self.database
    }
}
// Existing data tools always work on exactly one workspace. The window owns
// profiles, preferences and the routing table, never the Redis data itself.
impl std::ops::Deref for Desk {
    type Target = Workspace;
    fn deref(&self) -> &Workspace {
        &self.live
    }
}
impl std::ops::DerefMut for Desk {
    fn deref_mut(&mut self) -> &mut Workspace {
        &mut self.live
    }
}
impl Workspace {
    fn new(uid: u64, runtime: &tokio::runtime::Handle, w: &mut Window, cx: &mut Cx) -> Self {
        let (worker, events) = Worker::start_on(runtime);
        cx.spawn_in(w, async move |view, cx| {
            while let Ok(reply) = events.recv().await {
                if view
                    .update_in(cx, |this, w, cx| {
                        this.route_reply(uid, reply, w, cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            uid,
            target: None,
            connecting: false,
            reads: Reads::default(),
            active: None,
            worker,
            locked: false,
            busy: 0,
            tab: Tab::Home,
            status: tr("就绪").into(),
            err: false,
            confirm: None,
            pending: None,
            completion: None,
            expanded_server: None,
            history: HashMap::new(),
            logs: vec![],
            logs_loading: false,
            ops: operations::Operations::new(uid, w, cx),
            messages: messages::Messages::new(uid, w, cx),
            warning: String::new(),
            next: None,
            inspector: None,
            serial: 0,
            popup: None,
            dialog: None,
            database: DatabaseView::new(uid, w, cx),
            other_dbs: Default::default(),
            db_picker: None,
            db_counts: None,
        }
    }
}
impl DatabaseView {
    fn new(uid: u64, w: &mut Window, cx: &mut Cx) -> Self {
        let pattern = input("", tr("搜索 Key 或模式"), false, w, cx);
        let cmd = input("", "", false, w, cx);
        cx.subscribe(&pattern, move |this, field, event: &InputEvent, cx| {
            if this.uid != uid || this.pattern != field {
                return;
            }
            match event {
                InputEvent::PressEnter { .. } => this.submit_search(cx),
                InputEvent::Focus => {
                    this.tools.show_searches = !this.shelf.library.searches.is_empty()
                }
                InputEvent::Change => {
                    this.tools.show_searches = false;
                    if this.search.has_pending_input(&val(&field, cx)) {
                        this.reads.jump_from = None;
                    }
                }
                _ => return,
            }
            cx.notify();
        })
        .detach();
        cx.subscribe_in(&cmd, w, move |this, field, event: &InputEvent, w, cx| {
            if this.learn.visible() || this.uid != uid || &this.cmd != field {
                return;
            }
            match event {
                InputEvent::PressEnter { .. } if !this.script_visible() => {
                    this.execute(w, cx);
                    cx.notify()
                }
                InputEvent::Change => cx.notify(),
                InputEvent::Blur if this.completion.take().is_some() => cx.notify(),
                _ => {}
            }
        })
        .detach();
        // Replacing the token also emits Change. Keep the cycle only while the
        // selected suggestion and the caret are both still in place.
        cx.observe(&cmd, move |this, cmd, cx| {
            if this.uid != uid || this.cmd != cmd {
                return;
            }
            if let Some(completion) = &this.completion {
                let field = cmd.read(cx);
                if !completion.current(&field.value(), field.selected_range()) {
                    this.completion = None;
                    cx.notify();
                }
            }
        })
        .detach();
        Self {
            shelf: Shelf::new(w, cx),
            key_scroll: UniformListScrollHandle::new(),
            pattern,
            search: Default::default(),
            keys: key_tree::Browser::default(),
            tools: Default::default(),
            cmd,
            dock: None,
            console: console::Console::new(w, cx),
            consumers: consumers::Consumers::new(w, cx),
            journal: journal::Journal::new(w, cx),
            analysis: operations::Analysis::new(w, cx),
            pinned: None,
            page: Page::new(0, w, cx),
            background: Default::default(),
            tab_scroll: ScrollHandle::new(),
        }
    }
}
impl Desk {
    // Shared by normal exit and update installation, including parked sessions.
    fn exit_busy(&self) -> bool {
        self.catalog_pending.is_some()
            || self.sessions().any(|ws| {
                ws.pending.is_some()
                    || ws.tools.running()
                    || ws.ops.closing
                    || ws.messages.pending
                    || ws.consumers.running
                    || ws.journal.pending
                    || ws.console.running.is_some()
            })
    }
    fn can_exit(&mut self, w: &mut Window, cx: &mut Cx) -> bool {
        if self.exit_prompt {
            return false;
        }
        if self.exit_busy() {
            self.fail(tr("操作仍在进行，请先停止或等待完成后再退出"));
            cx.notify();
            return false;
        }
        let drafts: usize = self.sessions().map(|ws| ws.draft_count(cx)).sum();
        if drafts == 0 {
            return true;
        }
        self.exit_prompt = true;
        let answer = w.prompt(
            PromptLevel::Warning,
            &tf!(
                "仍有 {drafts} 份未保存的 Key 草稿",
                "{drafts} unsaved key drafts"
            ),
            Some(tr("退出将丢弃所有连接和 DB 中的草稿，包括后台标签页。")),
            &[
                PromptButton::cancel(tr("继续编辑")),
                PromptButton::new(tr("放弃草稿并退出")),
            ],
            cx,
        );
        cx.spawn(async move |view, cx| {
            let discard = matches!(answer.await, Ok(1));
            let _ = view.update(cx, |this, c| {
                this.exit_prompt = false;
                if discard {
                    c.quit();
                }
            });
        })
        .detach();
        false
    }
    fn receive(&mut self, reply: desk_session::Reply, w: &mut Window, cx: &mut Cx) {
        if self.worker.current() != reply.session {
            return;
        }
        // A background survey never occupies a serial request slot.
        if !matches!(reply.result, Ok(Event::Surveyed(_))) {
            self.busy = self.busy.saturating_sub(1);
        }
        if !self.reads.accept(reply.ticket) {
            cx.notify();
            return;
        }
        if reply.ticket.is_some() && self.reads.observing == reply.ticket {
            self.reads.observing = None;
            self.observed(reply.result, w, cx);
            return;
        }
        match reply.result {
            Ok(e) => self.handle(e, w, cx),
            Err(e) => {
                self.tools.background_error(format!("{e:#}"));
                if let Some(dialog) = &mut self.dialog {
                    dialog.error = Some(format!("{e:#}"));
                }
                if self.connecting && self.active.is_none() {
                    self.connecting = false;
                    self.tab = Tab::Settings;
                }
                self.pending = None;
                if reply.ticket.is_some() && self.page.doc.is_none() && self.page.added.is_some() {
                    self.fail(tf!(
                        "已添加，重新读取失败 · {e:#}",
                        "Added, but reload failed · {e:#}"
                    ));
                } else {
                    self.fail(format!("{e:#}"))
                }
            }
        }
        cx.notify();
    }
    fn new(runtime: tokio::runtime::Handle, w: &mut Window, cx: &mut Cx) -> Self {
        cx.spawn_in(w, async move |view, cx| {
            let mut tick = 0;
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                tick = (tick + 1) % 3;
                if view
                    .update_in(cx, |this, w, cx| {
                        this.poll_page(w, cx);
                        this.poll_updates(cx);
                        if tick != 0
                            && this.busy == 0
                            && this.active.is_some()
                            && this.tab == Tab::Data
                            && !this.learn.visible()
                            && this.db_picker.is_none()
                            && !this.tools.running()
                            && this.shelf.section == library::Section::Keys
                        {
                            let keys = this.keys.missing_stats();
                            if !keys.is_empty() {
                                this.send(Req::KeyStats(keys));
                            }
                        }
                        if this.tab == Tab::Journal
                            && this.journal.check.is_some()
                            && this
                                .journal
                                .selected
                                .and_then(|id| this.journal.row(id))
                                .is_none_or(|r| this.journal.remaining(r) == 0)
                        {
                            this.journal.check = None;
                            cx.notify();
                        }
                        if this.tools.running()
                            || (this.console_visible() && this.console.running.is_some())
                        {
                            cx.notify();
                        }
                        if this.tab == Tab::Operations && this.analysis.progress.is_some() {
                            cx.notify();
                        }
                        if this.tab == Tab::Data
                            && (this.page.expiry.is_some_and(|t| t.ticking())
                                || this.dialog.is_some())
                        {
                            cx.notify();
                        }
                        if tick == 0 {
                            for session in this.parked.values_mut() {
                                if session.active.is_some()
                                    && session.busy == 0
                                    && session.worker.send(Req::Tick(None), None).is_ok()
                                {
                                    session.busy += 1;
                                }
                            }
                        }
                        if tick == 0
                            && this.db_picker.is_none()
                            && this.active.is_some()
                            && (this.busy == 0
                                || (this.busy == 1 && this.reads.observing.is_some()))
                            && !this.tools.running()
                        {
                            let visible = if this.tab == Tab::Data {
                                this.page.doc.as_ref().map(|d| d.key.clone())
                            } else {
                                None
                            };
                            this.send(Req::Tick(visible));
                            if this.tab == Tab::Operations
                                && this.ops.page == operations::Page::Clients
                                && this.ops.auto
                            {
                                this.fetch_clients();
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let desk = cx.weak_entity();
        w.on_window_should_close(cx, move |w, cx| {
            desk.upgrade()
                .is_none_or(|d| d.update(cx, |d, c| d.can_exit(w, c)))
        });
        let focus = cx.focus_handle();
        w.focus(&focus, cx);
        let (store, storage_error) = match Store::open() {
            Ok(db) => (Some(db), None),
            Err(e) => (None, Some(e.to_string())),
        };
        let language = store.as_ref().and_then(|s| s.language().ok().flatten());
        language::Language::apply(language.as_deref() == Some("en"), cx);
        let live = Workspace::new(1, &runtime, w, cx);
        let theme = palette::Choice::load(store.as_ref());
        theme.apply(w, cx);
        cx.observe_window_appearance(w, |s, w, c| {
            if s.theme == palette::Choice::System {
                s.theme.apply(w, c);
            }
        })
        .detach();
        // Saving a profile may involve the OS keychain. Keep its lifetime
        // independent from connections being opened or closed in the meantime.
        let (catalog, updates) = Worker::start_on(&runtime);
        cx.spawn_in(w, async move |view, cx| {
            while let Ok(reply) = updates.recv().await {
                if view
                    .update_in(cx, |this, w, c| {
                        let change = this.catalog_pending.take();
                        match reply.result {
                            Ok(event) => {
                                this.handle(event, w, c);
                                match change {
                                    Some(CatalogChange::Remove(id)) => {
                                        if this.tab == Tab::Settings && this.settings.p.id == id {
                                            this.go_home(w, c);
                                        }
                                        this.note(tr("已删除连接配置"));
                                    }
                                    Some(CatalogChange::Save(message)) => this.note(message),
                                    None => {}
                                }
                                if this.tab == Tab::Home {
                                    this.clear_unmatched_filter(w, c);
                                }
                            }
                            Err(e) => this
                                .fail(tf!("配置更新失败 · {e:#}", "Profile update failed · {e:#}")),
                        }
                        c.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        let mut d = Self {
            updates: update::Updates::new(store.as_ref()),
            runtime,
            live,
            parked: Default::default(),
            last_id: 1,
            learn: learning::Learning::new(store.as_ref(), w, cx),
            store,
            states: HashMap::new(),
            theme,
            top_menu: None,
            last_workspace: None,
            nav_anchors: Default::default(),
            quick: None,
            refresh_menu: false,
            storage_error,
            profiles: vec![],
            connection_menu: false,
            connection_filter: Self::connection_search(w, cx),
            connections: Default::default(),
            widths: views::PanelWidths::new(cx),
            settings: form::Form::new(Profile::local(), Secrets::default(), w, cx),
            catalog,
            catalog_pending: None,
            exit_prompt: false,
            focus,
        };
        if let Some(store) = &d.store {
            match store.list() {
                Ok(profiles) => d.update_catalog(profiles),
                Err(e) => {
                    d.storage_error =
                        Some(tf!("无法读取连接配置 · {e}", "Cannot read profiles · {e}"))
                }
            }
        }
        match workspace::startup_profiles(std::env::args().skip(1)) {
            Ok(profiles) => {
                for p in profiles.into_iter().rev() {
                    d.intent(Intent::Connect(Box::new(p), None), w, cx);
                }
            }
            Err(e) => d.fail(e.to_string()),
        }
        d
    }
    fn update_profile(&mut self, request: Req, change: CatalogChange) {
        if self.catalog_pending.is_some() {
            self.fail(tr("正在更新连接配置，请稍候"));
            return;
        }
        match self.catalog.send(request, None) {
            Ok(()) => self.catalog_pending = Some(change),
            Err(e) => self.fail(e.to_string()),
        }
    }
    fn send(&mut self, r: Req) {
        if let Req::Get(key, ..) = &r {
            self.page.key = Some(key.clone());
        }
        if matches!(r, Req::Connect(..) | Req::Disconnect) {
            self.busy = 0;
            self.reads.document = None;
            self.reads.stats = None;
            self.reads.scan = None;
        }
        if matches!(r, Req::Get(..) | Req::Connect(..) | Req::Disconnect) {
            self.page.added = None;
        }
        let ticket = self.reads.issue(&r);
        if matches!(r, Req::Lock(true))
            && let Some(progress) = &self.console.running
        {
            progress.cancel();
        }
        let console = if let Req::Script(plan, _) = &r {
            Some(plan.progress.clone())
        } else {
            None
        };
        let connecting = matches!(r, Req::Connect(..));
        let saving = matches!(r, Req::Save(..));
        let bulk = matches!(
            r,
            Req::Inspect(_) | Req::Bulk(..) | Req::PrepareCopy(..) | Req::Copy(..)
        );
        match self.worker.send(r, ticket) {
            Ok(_) => {
                self.busy += 1;
                if console.is_some() {
                    self.console.running = console;
                    if !self.console.interactive {
                        self.console.result = None;
                    }
                }
            }
            Err(e) => {
                self.reads.accept(ticket);
                if connecting {
                    self.connecting = false;
                }
                if console.is_some() {
                    self.console_error(e.to_string());
                    return;
                }
                if bulk {
                    self.tools.background_error(e.to_string());
                }
                if saving {
                    self.pending = None;
                }
                self.fail(e.to_string())
            }
        }
    }
    fn fail(&mut self, s: impl Into<String>) {
        self.err = true;
        self.status = s.into()
    }
    fn note(&mut self, s: impl Into<String>) {
        self.err = false;
        self.status = s.into()
    }
    fn write(&mut self, s: String, w: &mut Window, cx: &mut App) {
        self.page.preview = None;
        self.page.inline = None;
        self.page.presentation = None;
        self.page.editor.update(cx, |e, cx| {
            e.set_highlighter("plaintext", cx);
            e.set_value(s, w, cx);
        });
        self.page.analyze(cx);
    }
    fn show_json(&mut self, view: json::Presentation, w: &mut Window, cx: &mut App) {
        self.page.editor.update(cx, |e, cx| {
            e.set_highlighter("json", cx);
            e.set_value(view.pretty.clone(), w, cx);
        });
        self.page.inline = None;
        self.page.presentation = Some(view);
        self.page.analyze(cx);
    }
    fn handle(&mut self, e: Event, w: &mut Window, cx: &mut Cx) {
        match e {
            Event::Profiles(profiles) => self.update_catalog(profiles),
            Event::Edit(p, s) => {
                if self.tab != Tab::Settings || self.settings.p.id != p.id {
                    return;
                }
                self.settings = form::Form::new(p, s, w, cx);
                self.settings.credentials_loaded = true;
                self.note(tr("编辑连接"))
            }
            Event::Connected(mut p, msg) => {
                // The worker may be reconnecting with a profile renamed since it started.
                if let Some(target) = &self.target {
                    p.name.clone_from(&target.name);
                }
                self.locked = p.production;
                let first = self.active.is_none() && !self.shelf.loaded;
                self.connecting = false;
                // target retains the configured default DB across automatic reconnects.
                self.active = Some(p);
                if first {
                    self.record_connection_open();
                    self.load_library();
                }
                if first || self.tab == Tab::Settings {
                    self.tab = Tab::Data;
                }
                self.note(tr("连接成功"));
                self.expanded_server = None;
                self.history.clear();
                self.refresh_keys();
                self.warning = msg;
                self.send(Req::Tick(None));
                self.refresh_instance_panel();
            }
            Event::Databases(list) => self.receive_databases(list),
            Event::SelectedDb(result) => self.finish_db_switch(result, w, cx),
            Event::Disconnected => {
                self.note(tr("连接已断开"));
                self.tab = Tab::Settings
            }
            Event::Lost(s) => {
                self.db_picker = None;
                self.db_counts = None;
                if self.console.running.is_some() {
                    self.console_error(s.clone());
                }
                self.console.recall = Default::default();
                self.console.clear_screen();
                self.inspector = None;
                self.pinned = None;
                self.reads = Reads::default();
                self.tools = Default::default();
                self.logs.clear();
                self.logs_loading = false;
                self.ops.clear_peers();
                self.ops.fetching = false;
                self.ops.closing = false;
                let ws = &mut self.live;
                ws.messages.pending = false;
                ws.messages.subscription = None;
                ws.messages.paused = false;
                ws.messages.waiting = 0;
                ws.messages.error =
                    Some(tr("连接已中断，重连后请重新订阅。历史消息仅供参考。").into());
                ws.messages.receipt = None;
                for view in std::iter::once(&mut ws.database).chain(ws.other_dbs.values_mut()) {
                    view.analysis.reset_session();
                    view.journal.reset_pending();
                    view.consumers.page = None;
                    view.consumers.running = false;
                    view.consumers.selected.clear();
                    view.consumers.back.clear();
                    view.consumers.detail = None;
                    view.consumers.result = None;
                    view.consumers.error = None;
                }
                self.locked = true;
                self.popup = None;
                self.dialog = None;
                self.active = None;
                self.connecting = true;
                self.confirm = None;
                self.pending = None;
                self.expanded_server = None;
                self.history.clear();
                self.busy = 1;
                self.fail(s)
            }
            Event::History(r) => self.history_loaded(r, cx),
            Event::Verified(id, r) => self.verified(id, r),
            Event::Restored(r) => self.restored(r, w, cx),
            Event::Listening(r) => self.listened(r, w, cx),
            Event::Published(r) => self.published(r),
            Event::Stream(r) => self.stream_loaded(r, w, cx),
            Event::Entry(id, r) => self.entry_loaded(id, r, w, cx),
            Event::Settled(r) => self.stream_settled(r),
            Event::Locked(l) => {
                self.locked = l;
                self.note(if l {
                    tr("生产环境已锁定")
                } else {
                    tr("当前会话已解锁")
                })
            }
            Event::Preview(file, path) => self.review_import(file, path, w, cx),
            Event::Finished(report) => self.finish_bulk(report, w, cx),
            Event::CopyReady(plan) => {
                self.tools.sheet = Some(management::Sheet::Ready(plan, false));
            }
            Event::KeyStats(entries) => {
                let now = std::time::Instant::now();
                if self.keys.stats.len() > 512 {
                    self.keys.stats.clear();
                }
                for (k, v) in entries {
                    self.keys.stats.insert(k, (v, now));
                }
            }
            Event::Batch(b) => {
                let jump = self.reads.jump_from.take() == Some(self.page.id)
                    && self.tab == Tab::Data
                    && !self.learn.visible()
                    && self.db_picker.is_none()
                    && self.quick.is_none()
                    && self.shelf.section == library::Section::Keys
                    && self.search.query == val(&self.pattern, cx);
                if self.search.literal().is_some() {
                    self.keys.expand(true);
                }
                self.keys.extend(b.keys, b.kinds);
                self.next = b.next;
                if !b.warning.is_empty() {
                    self.warning = b.warning
                }
                if !self.warning.is_empty() {
                    self.fail(tf!(
                        "结果可能不完整 · {}",
                        "Results may be incomplete · {}",
                        self.warning
                    ))
                } else if self.search.literal().is_some() && self.keys.len() == 0 {
                    self.note(tr("未找到符合条件的 Key"))
                } else {
                    self.note(tf!("已加载 {} 个 Key", "Loaded {} keys", self.keys.len()))
                }
                if jump && let Some(key) = self.keys.keys().first() {
                    self.intent(Intent::Key(key.clone()), w, cx);
                }
            }
            Event::Doc(doc) => {
                self.record(Item::Key(doc.key.clone()));
                self.live
                    .database
                    .page
                    .pages
                    .record(self.live.database.page.doc.as_ref(), &doc);
                self.keys.set_kind(&doc.key, &doc.kind);
                let selected = self
                    .page
                    .added
                    .as_ref()
                    .and_then(|a| doc.rows.iter().position(|row| row.field == a.first))
                    .or_else(|| {
                        self.page
                            .edited_field
                            .as_ref()
                            .and_then(|f| doc.rows.iter().position(|r| &r.field == f))
                    })
                    .unwrap_or_default();
                self.page.edited_field = None;
                self.page.expiry = Some(ExpiryClock::new(if doc.ttl < 0 {
                    doc.ttl
                } else {
                    doc.ttl.saturating_mul(1000)
                }));
                self.page.watch.clear_changes();
                self.page.sync_filter(&doc, w, cx);
                self.page.doc = Some(doc);
                self.page.new_key = None;
                self.reset_member_scroll(selected);
                self.select(selected, w, cx);
                if let Some(a) = &self.page.added {
                    self.note(tf!(
                        "已添加 {} 项，原过期时间不变",
                        "Added {} items. TTL unchanged.",
                        a.count
                    ))
                } else {
                    self.note(tr("读取完成"))
                }
            }
            Event::Ttl(key, ms) => self.received_ttl(&key, ms),
            Event::Saved(saved) => {
                let Some(m) = self.pending.take() else { return };
                if matches!(
                    m.action,
                    Edit::Delete
                        | Edit::RenameKey(_)
                        | Edit::CloneKey(_)
                        | Edit::CopyToDb(..)
                        | Edit::Expire(_)
                ) {
                    self.key_saved(m, saved, w, cx);
                    return;
                }
                match saved {
                    Saved::Ttl(_) => unreachable!(),
                    Saved::Emptied => {
                        self.remove_deleted_key(&m.key, w, cx);
                        self.note(tr("已删除最后一项，Redis 已移除该 Key"));
                    }
                    Saved::HashConflicts(conflicts) => {
                        let count = conflicts.len();
                        if let Some(grid) = &mut self.page.grid {
                            grid.mark_conflicts(conflicts);
                        }
                        self.fail(tf!(
                            "{count} 个字段已变化或已存在，本批未写入",
                            "{count} fields changed or already exist. Nothing written."
                        ));
                    }
                    Saved::Occupied(indices) => {
                        if let Some(form) = &mut self.page.appending {
                            form.table.mark_occupied(&indices, w, cx);
                        }
                        self.fail(tf!("{} 项已存在，本次未写入。已标出冲突行。", "{} items already exist. Nothing written. Conflicting rows highlighted.",
                            indices.len()
                        ));
                    }
                    Saved::Added(added) => {
                        let (cursor, start) = self
                            .page
                            .doc
                            .as_ref()
                            .map(|doc| added.page(doc))
                            .unwrap_or_default();
                        self.page.appending = None;
                        self.page.doc = None;
                        self.page.conflict = None;
                        self.page.original.clear();
                        self.write(String::new(), w, cx);
                        set(&self.page.filter, "", w, cx);
                        self.note(tf!(
                            "已添加 {} 项，正在刷新数据",
                            "Added {} items. Refreshing…",
                            added.count
                        ));
                        self.send(Req::Get(m.key, cursor, start, MemberMode::Browse));
                        if self.reads.document.is_some() {
                            self.page.added = Some(added);
                        }
                    }
                    Saved::Done => {
                        if let Edit::PatchHash(changes) = m.action {
                            self.grid_saved(changes, w, cx);
                            return;
                        }
                        self.note(tr("操作成功"));
                        self.page.conflict = None;
                        self.page.original = self.page.text(cx);
                        self.page.inline = None;
                        let mut filter = String::new();
                        let mut cursor = 0;
                        let mut mode = MemberMode::Browse;
                        if let Some(d) = &self.page.doc {
                            if m.action == Edit::Update
                                && matches!(m.kind.as_str(), "hash" | "list" | "json" | "zset")
                            {
                                mode = d.mode;
                                filter = d.filter.clone();
                                cursor = d.cursor;
                                self.page.edited_field = Some(m.field);
                            } else if let Edit::Rename(new) = &m.action
                                && d.mode == MemberMode::Exact
                            {
                                filter = new.clone();
                                mode = MemberMode::Exact;
                            } else if m.action == Edit::Remove
                                && matches!(m.kind.as_str(), "hash" | "set")
                            {
                                mode = d.mode;
                                filter = d.filter.clone();
                            }
                        }
                        self.page.doc = None;
                        self.page.new_key = None;
                        self.page.appending = None;
                        self.refresh_keys();
                        set(&self.page.filter, filter.clone(), w, cx);
                        self.send(Req::Get(m.key, cursor, filter, mode));
                    }
                    Saved::Missing => {
                        self.keys.remove(&m.key);
                        self.tools.selected.remove(&m.key);
                        if matches!(
                            m.action,
                            Edit::Remove | Edit::GroupDelete | Edit::GroupAdd | Edit::PatchHash(_)
                        ) {
                            self.received_ttl(&m.key, -2);
                            self.fail(tr("Key 已不存在，操作已取消，草稿已保留"));
                            return;
                        }
                        self.page.expiry = None;
                        self.page.key = None;
                        self.page.new_key = Some(create::NewKey::new(Some(&m), w, cx));
                        self.page.doc = None;
                        self.page.appending = None;
                        self.page.original.clear();
                        self.page.conflict = None;
                        self.write(String::new(), w, cx);
                        self.fail(tr(
                            "Key 已不存在，已保留草稿。请核对内容、名称与 TTL 后重建。",
                        ))
                    }
                    Saved::Changed(latest) => {
                        self.page.conflict = Some(latest);
                        self.fail(tr("检测到并发修改，未写入"))
                    }
                    Saved::Conflict(reason) => {
                        self.page.conflict = None;
                        self.fail(tf!(
                            "未写入，草稿已保留 · {reason}",
                            "Not written. Draft retained · {reason}"
                        ))
                    }
                }
            }
            Event::Output(s) => self.finish_command(
                desk_session::ConsoleReport {
                    text: s,
                    completed: 1,
                    total: 1,
                    ..Default::default()
                },
                w,
                cx,
            ),
            Event::Ran(report) => self.finish_command(report, w, cx),
            Event::Sample(rows, ttl) => {
                if let Some((key, ms)) = ttl {
                    self.received_ttl(&key, ms);
                }
                for mut r in rows {
                    // Keep one set of counts, not a copy in every chart sample.
                    self.db_counts = r.key_counts.take();
                    let h = self.history.entry(r.node.clone()).or_default();
                    if h.len() >= 60 {
                        h.pop_front();
                    }
                    h.push_back(r);
                }
            }
            Event::Surveyed(result) => self.finish_survey(result),
            Event::Clients(list) => self.receive_clients(list, cx),
            Event::ClientClosed(result) => self.after_close(result),
            Event::Logs(rows) => {
                self.logs_loading = false;
                self.logs = rows;
                if self.tab == Tab::Slow {
                    self.note(tr("已读取慢查询"))
                }
            }
            Event::Note(s) => self.note(s),
        }
    }
    fn submit_search(&mut self, cx: &App) {
        if self.active.is_none()
            || self.db_picker.is_some()
            || self.confirm.is_some()
            || self.tools.sheet.is_some()
            || self.dialog.is_some()
        {
            return;
        }
        let query = val(&self.pattern, cx);
        if self.shelf.library.remember_search(&query) {
            self.persist_library();
        }
        self.apply_search(cx);
        if self.search.literal().is_some() && self.reads.scan.is_some() {
            self.reads.jump_from = Some(self.page.id);
        }
    }
    fn apply_search(&mut self, cx: &App) {
        if self.active.is_none() || self.confirm.is_some() || self.tools.running() {
            return;
        }
        self.tools.show_searches = false;
        let query = val(&self.pattern, cx);
        if self.search.has_pending_input(&query) {
            self.key_scroll = UniformListScrollHandle::new();
            self.keys.clear(true);
            self.search.query = query;
        }
        self.refresh_keys();
    }
    // A refresh must never submit text typed since the last explicit search.
    fn refresh_keys(&mut self) {
        self.keys.clear(false);
        self.tools.stale_keys = false;
        self.tools.clear_selection();
        self.warning.clear();
        self.next = self.search.literal().is_none().then(Scan::default);
        self.send(self.search.scan(Scan::default()))
    }
    fn select(&mut self, i: usize, w: &mut Window, cx: &mut App) {
        self.page.preview = None;
        self.page.inline = None;
        self.page.clear_find(cx);
        self.page.grid = None;
        self.page.selected = i;
        self.page
            .member_scroll
            .scroll_to_item(i, ScrollStrategy::Center);
        self.page.conflict = None;
        self.page.appending = None;
        let row = self
            .page
            .doc
            .as_ref()
            .and_then(|d| d.rows.get(i))
            .cloned()
            .unwrap_or_default();
        self.page.original = row.text;
        set(
            &self.page.field,
            if self.page.doc.as_ref().is_some_and(|d| d.kind == "stream") {
                String::new()
            } else {
                row.field
            },
            w,
            cx,
        );
        if !row.binary
            && self.page.original.len() <= 131072
            && self.page.doc.as_ref().is_some_and(|d| {
                !d.truncated
                    && (d.kind == "json"
                        || (matches!(d.kind.as_str(), "string" | "hash" | "list")
                            && self.page.original.trim_start().starts_with(['{', '['])))
            })
            && let Ok(view) = json::Presentation::new(self.page.original.clone())
        {
            self.show_json(view, w, cx);
        } else {
            self.write(self.page.original.clone(), w, cx);
        }
    }
    fn intent(&mut self, op: Intent, w: &mut Window, cx: &mut Cx) {
        if self.pending.is_some() {
            self.fail(tr("请等待写入结果"));
            return;
        }
        if self.confirm.is_some() || self.dialog.is_some() {
            return;
        }
        if matches!(&op, Intent::SelectRow(i) if *i==self.page.selected) {
            return;
        }
        if let Intent::Connect(ref p, _) = op {
            if let Some(uid) = self.session_id(&p.id) {
                if uid != self.uid && !self.activate_workspace(uid, w, cx) {
                    return;
                }
            } else {
                self.start_connection(op, w, cx);
                return;
            }
        }
        if matches!(op, Intent::Connect(..) | Intent::Disconnect) && self.console.running.is_some()
        {
            self.fail(tr("请先停止脚本或等待当前命令结束"));
            return;
        }
        let discards = match &op {
            Intent::Key(_) | Intent::New(_) | Intent::Switch(_) => false,
            Intent::Close(id) => self.find_page(*id).is_some_and(|p| p.dirty(cx)),
            Intent::Connect(..) | Intent::Disconnect => self.draft_count(cx) > 0,
            _ => self.page.dirty(cx),
        };
        if discards {
            self.confirm = Some(Confirm::Discard(Box::new(op)));
            return;
        }
        self.apply(op, w, cx)
    }
    fn apply(&mut self, op: Intent, w: &mut Window, cx: &mut Cx) {
        match op {
            Intent::Connect(..) => self.start_connection(op, w, cx),
            Intent::Disconnect => self.disconnect(w, cx),
            Intent::Open(k, cursor, filter, mode) => {
                self.send(Req::Get(k, cursor, filter, mode));
            }
            Intent::RevertValue => {
                self.select(self.page.selected, w, cx);
                self.note(tr("已还原到本地原值"));
            }
            Intent::Refresh => {
                if let Some(d) = &self.page.doc {
                    self.send(Req::Get(d.key.clone(), d.cursor, d.filter.clone(), d.mode));
                }
            }
            Intent::Key(key) => self.open_key(key, w, cx),
            Intent::Switch(id) => self.switch_page(id, w, cx),
            Intent::Close(id) => self.close_page(id, w, cx),
            Intent::New(prefix) => {
                self.push_page(w, cx);
                let mut form = create::NewKey::new(None, w, cx);
                form.prefill(&prefix, w, cx);
                self.page.new_key = Some(form);
            }
            Intent::CancelCreate => {
                self.close_page(self.page.id, w, cx);
                self.note(tr("已取消创建"));
            }
            Intent::SelectRow(i) => self.select(i, w, cx),
            Intent::Reload => {
                if let Some(d) = &self.page.doc {
                    let (mode, query) = self.page.member_query(&d.kind, cx);
                    self.send(Req::Get(d.key.clone(), 0, query, mode))
                }
            }
            Intent::Append(position) => {
                self.page.inline = None;
                let Some(kind) = self
                    .page
                    .doc
                    .as_ref()
                    .and_then(|d| TYPES.into_iter().find(|&t| t == d.kind))
                    .filter(|t| !matches!(*t, "string" | "json"))
                else {
                    return;
                };
                if self.page.dirty(cx) {
                    self.select(self.page.selected, w, cx);
                }
                let table = rows::Rows::new(kind, "", "", w, cx);
                table.focus(0, w, cx);
                self.page.appending = Some(rows::Append { table, position });
                self.page.added = None;
            }
            Intent::CloseGrid => {
                if self.page.grid.take().is_some_and(|g| g.refresh_on_exit) {
                    self.apply(Intent::Refresh, w, cx);
                }
                w.focus(&self.focus, cx);
            }
            Intent::CancelAppend => {
                self.page.appending = None;
                self.page
                    .member_scroll
                    .scroll_to_item(self.page.selected, ScrollStrategy::Center);
                self.note(tr("已取消添加"));
            }
        }
    }
    fn change(&self, mut action: Edit, cx: &App) -> Result<Change> {
        ensure!(self.active.is_some(), tr("请先建立连接"));
        ensure!(!self.locked, tr("生产环境只读"));
        if action == Edit::Create {
            let change = self
                .page
                .new_key
                .as_ref()
                .context(tr("请先打开新建 Key"))?
                .change(cx)?;
            ensure!(
                self.page_for(&change.key).is_none(),
                tr("同名 Key 已在标签页中打开，请核对名称或先关闭旧标签")
            );
            return Ok(change);
        }
        let d = self.page.doc.as_ref().context(tr("请选择 Key"))?;
        ensure!(
            !d.truncated || action == Edit::Delete,
            tr("部分预览不可保存")
        );
        let kind = d.kind.clone();
        if action == Edit::Append {
            let form = self
                .page
                .appending
                .as_ref()
                .context(tr("请先打开添加表格"))?;
            return Ok(Change {
                action: Edit::AppendRows(form.table.checked(cx)?, form.position),
                key: d.key.clone(),
                kind,
                field: String::new(),
                text: String::new(),
                original: None,
                ttl: None,
            });
        }
        if action == Edit::Update && self.page.checks_json() {
            ensure!(
                !self.page.pending_json_path(cx),
                tr("路径尚未查询，请先还原路径或查询后再编辑")
            );
            json::validate(&self.page.editor.read(cx).value()).map_err(anyhow::Error::msg)?;
        }
        let mut field = val(&self.page.field, cx);
        if matches!(action, Edit::Update | Edit::Remove) {
            let row = self
                .page
                .doc
                .as_ref()
                .and_then(|d| d.rows.get(self.page.selected))
                .context(tr("请先选择编辑项"))?;
            ensure!(!row.binary, tr("二进制预览只读"));
            if kind == "zset" && action == Edit::Update && field != row.field {
                action = Edit::Rename(field.clone())
            }
            field = row.field.clone();
        }
        Ok(Change {
            action,
            key: d.key.clone(),
            kind,
            field,
            text: self.page.text(cx),
            original: Some(self.page.original.clone()),
            ttl: None,
        })
    }
    fn submit(&mut self, action: Edit, cx: &App) {
        match self.change(action, cx) {
            Ok(m) if m.risk() == Risk::Confirm || m.action.is_create() => {
                self.confirm = Some(Confirm::Save(m))
            }
            Ok(m) => self.commit(m, false),
            Err(e) => self.fail(e.to_string()),
        }
    }
    fn commit(&mut self, m: Change, confirmed: bool) {
        if self.pending.is_some() || self.busy > 0 {
            self.fail(tr("请等待当前操作结束再提交"));
            return;
        }
        self.pending = Some(m.clone());
        self.send(Req::Save(m, confirmed))
    }
    fn confirm(&mut self, w: &mut Window, cx: &mut Cx) {
        match self.confirm.take() {
            Some(Confirm::ClearReceipts) => self.journal_request(Req::ClearReceipts(true)),
            Some(Confirm::Restore(id)) => self.restore_record(id, cx),
            Some(Confirm::ClearHistory) => self.clear_recent(),
            Some(Confirm::Client(peer)) => self.close_client(peer),
            Some(Confirm::Publish(p)) => self.publish(p),
            Some(Confirm::Settle(m)) => self.settle_stream(m),
            Some(Confirm::Unlock) => self.send(Req::Lock(false)),
            Some(Confirm::Remove(p)) => {
                let change = CatalogChange::Remove(p.id.clone());
                self.update_profile(Req::Remove(p), change);
            }
            Some(Confirm::DisconnectSession(uid)) => self.disconnect_from_home(uid, true, w, cx),
            Some(Confirm::Save(m)) => self.commit(m, true),
            Some(Confirm::Console(line)) => self.submit_script(line, true, w, cx),
            Some(Confirm::Discard(op)) => self.apply(*op, w, cx),
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{MemberMode, Profile, Reads, Req, Scan, Secrets};
    #[test]
    fn metadata_replies_expire_on_a_new_search() {
        let mut reads = Reads::default();
        let old = reads.issue(&Req::KeyStats(vec![b"a".to_vec()]));
        let scan = reads.issue(&Req::Scan("*".into(), Scan::default(), Default::default()));
        assert!(!reads.accept(old));
        assert!(reads.accept(scan));
    }
    #[test]
    fn abandoned_connection_tests_cannot_update_home_or_the_next_form() {
        let mut reads = Reads::default();
        let test = Req::Test(Profile::local(), Secrets::default());
        let old = reads.issue(&test);
        assert!(!reads.loading_credentials());
        reads.form = None;
        assert!(!reads.accept(old));
        let second = reads.issue(&test);
        let latest = reads.issue(&Req::Edit(Profile::local()));
        assert!(!reads.accept(second));
        assert!(reads.loading_credentials());
        assert!(reads.accept(latest));
        assert!(!reads.loading_credentials());
    }
    #[test]
    fn explicit_navigation_supersedes_watch_and_pending_jump() {
        let mut reads = Reads::default();
        let watch = reads.issue(&Req::Get(
            b"old".to_vec(),
            0,
            String::new(),
            MemberMode::Browse,
        ));
        reads.observing = watch;
        let lookup = reads.issue(&Req::Lookup(b"exact".to_vec(), Default::default()));
        reads.jump_from = Some(1);
        let query = reads.issue(&Req::Scan(
            "new*".into(),
            Scan::default(),
            Default::default(),
        ));
        let page = reads.issue(&Req::Get(
            b"new".to_vec(),
            0,
            String::new(),
            MemberMode::Exact,
        ));
        assert_eq!(reads.observing, None);
        assert_eq!(reads.jump_from, None);
        assert!(!reads.accept(watch));
        assert!(!reads.accept(lookup));
        assert!(reads.accept(query));
        assert!(reads.accept(page));
    }

    #[test]
    fn only_latest_selection_and_pattern_can_update_the_view() {
        let mut reads = Reads::default();
        let first = reads.issue(&Req::Get(
            b"one".to_vec(),
            0,
            String::new(),
            MemberMode::Browse,
        ));
        let scan = reads.issue(&Req::Scan(
            "a:*".into(),
            Scan::default(),
            Default::default(),
        ));
        let second = reads.issue(&Req::Get(
            b"two".to_vec(),
            0,
            String::new(),
            MemberMode::Browse,
        ));
        let latest = reads.issue(&Req::Scan(
            "b:*".into(),
            Scan::default(),
            Default::default(),
        ));
        assert!(!reads.accept(first));
        assert!(reads.accept(None));
        assert!(reads.accept(second));
        assert!(!reads.accept(scan));
        assert!(reads.accept(latest));
        assert!(!reads.accept(second));
    }
}
