use super::*;

use desk_core::i18n::tr;
use desk_core::tf;

pub(crate) fn display_key(value: &[u8]) -> String {
    if value.is_empty() {
        return tr("(空 Key)").into();
    }
    match std::str::from_utf8(value) {
        Ok(text) if !text.chars().any(char::is_control) => preview(text, 180),
        _ => {
            let mut text: String = value
                .iter()
                .take(80)
                .map(|byte| format!("\\x{byte:02x}"))
                .collect();
            if value.len() > 80 {
                text.push('…');
            }
            text
        }
    }
}

pub(super) const BAR_HEIGHT: f32 = 50.;
pub(super) const RAIL: f32 = 52.;
const RAIL_TOP: f32 = 11.;
const RAIL_ITEM: f32 = 36.;
const RAIL_GAP: f32 = 7.;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TopMenu {
    More,
    Settings,
}

// Measure the actual button edges so menus follow window controls, translations,
// long DB numbers and the production lock on every platform.
#[derive(Default, Clone)]
pub(super) struct NavAnchor(std::rc::Rc<std::cell::Cell<Pixels>>);
impl NavAnchor {
    pub(super) fn offset(&self) -> Pixels {
        self.0.get().max(px(8.))
    }
    fn wrap(&self, child: impl IntoElement, left: bool) -> Div {
        let edge = self.0.clone();
        row()
            .on_children_prepainted(move |bounds, w, _| {
                if let Some(b) = bounds.first() {
                    edge.set(if left {
                        b.origin.x
                    } else {
                        w.viewport_size().width - b.right()
                    });
                }
            })
            .child(child)
    }
}

#[derive(Default)]
pub(crate) struct NavAnchors {
    settings: NavAnchor,
    pub(super) connection: NavAnchor,
    pub(super) db: NavAnchor,
}

const PRIMARY: [Tab; 3] = [Tab::Data, Tab::Messages, Tab::Monitor];
const OPS: [Tab; 3] = [Tab::Slow, Tab::Operations, Tab::Journal];

fn nav_item(tab: Tab) -> (&'static str, &'static str) {
    match tab {
        Tab::Data => (tr("数据浏览"), "database"),
        Tab::Console => (tr("控制台"), "square-terminal"),
        Tab::Monitor => (tr("监控"), "activity"),
        Tab::Messages => (tr("发布订阅"), "radio"),
        Tab::Slow => (tr("慢查询"), "clock-3"),
        Tab::Operations => (tr("运维分析"), "chart-pie"),
        Tab::Journal => (tr("操作记录"), "rotate-ccw-clock"),
        Tab::Home => (tr("首页"), "house"),
        Tab::Settings => (tr("连接设置"), "settings"),
    }
}

fn group_title(name: &'static str) -> Div {
    muted(name).text_size(px(11.)).ml_2().mt_1().mb_1()
}
fn separator() -> Div {
    div().h(px(1.)).my_1().mx_1().bg(palette::rgb(EDGE))
}
fn option(
    id: &'static str,
    title: &'static str,
    icon: &'static str,
    on: bool,
    cx: &mut Cx,
    action: impl Fn(&mut Desk, &mut Window, &mut Cx) + 'static,
) -> Stateful<Div> {
    clickable(id, cx, move |s, w, c| {
        s.top_menu = None;
        action(s, w, c)
    })
    .h(px(34.))
    .px_2()
    .gap_2()
    .rounded_md()
    .when(on, |r| {
        r.bg(palette::rgb(SELECT)).text_color(palette::rgb(BLUE))
    })
    .hover(|r| r.bg(palette::rgb(HOVER)))
    .child(glyph(icon, 15., if on { BLUE } else { MUTED }))
    .child(title)
    .child(spacer())
    .when(on, |r| r.child(glyph("check", 14., BLUE)))
}

fn rail_item(
    id: &'static str,
    icon: &'static str,
    title: &'static str,
    active: bool,
    cx: &mut Cx,
    f: impl Fn(&mut Desk, &mut Window, &mut Cx) + 'static,
) -> Stateful<Div> {
    clickable(id, cx, f)
        .size(px(RAIL_ITEM))
        .justify_center()
        .rounded(px(8.))
        .tooltip(move |w, c| Tooltip::new(title).build(w, c))
        .text_color(palette::rgb(if active { FG } else { RAIL_FG }))
        .when(active, |v| v.bg(palette::rgb(RAIL_SELECTED)))
        .when(!active, |v| v.hover(|v| v.bg(palette::rgb(RAIL_HOVER))))
        .child(
            svg()
                .path(format!("icons/{icon}.svg"))
                .size(px(19.))
                .text_color(palette::rgb(if active { RAIL_ACCENT } else { RAIL_FG })),
        )
}
impl Desk {
    fn navigate(&mut self, tab: Tab, w: &mut Window, c: &mut Cx) {
        self.journal.check = None;
        self.tab = tab;
        match tab {
            Tab::Journal => {
                self.load_history();
                w.focus(&self.focus, c);
            }
            Tab::Messages => w.focus(&self.focus, c),
            Tab::Operations => self.open_ops(self.ops.page, w, c),
            Tab::Console => self.console_mode(self.console.multi, w, c),
            Tab::Slow => self.fetch_logs(),
            Tab::Monitor if self.busy == 0 => self.send(Req::Tick(None)),
            _ => {}
        }
    }

    fn show_top(&mut self, menu: TopMenu, w: &mut Window, c: &mut Cx) {
        self.completion = None;
        self.tools.show_searches = false;
        w.focus(&self.focus, c);
        self.top_menu = Some(menu);
    }

    pub(super) fn settings_button(&self, cx: &mut Cx) -> Div {
        let on = self.top_menu == Some(TopMenu::Settings);
        self.nav_anchors
            .settings
            .wrap(
                tool(
                    "app-settings",
                    "settings",
                    tr("设置"),
                    if on { BLUE } else { MUTED },
                    cx,
                    |s, w, c| s.show_top(TopMenu::Settings, w, c),
                )
                .when(on, |r| r.bg(palette::rgb(SELECT)))
                .when(self.updates.badge().is_some(), |r| {
                    r.relative().child(dot(RED).absolute().right_0().top_0())
                }),
                false,
            )
            .flex_shrink_0()
    }

    pub(super) fn top_picker(&self, menu: TopMenu, cx: &mut Cx) -> Div {
        let mut card = col()
            .absolute()
            .w(px(212.))
            .p(px(6.))
            .gap(px(2.))
            .rounded(px(10.))
            .bg(palette::rgb(PANEL))
            .border_1()
            .border_color(palette::rgb(LINE))
            .shadow_xl()
            .on_mouse_down(MouseButton::Left, |_, _, c| c.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, c| c.stop_propagation());
        match menu {
            TopMenu::More => {
                // Home and the primary buttons precede More.
                let offset = (1 + PRIMARY.len()) as f32 * (RAIL_ITEM + RAIL_GAP);
                card = card
                    .left(px(RAIL + 5.))
                    .top(px(BAR_HEIGHT + RAIL_TOP + offset))
                    .child(group_title(tr("开发工具")))
                    .child(
                        option(
                            "nav-messages",
                            tr("消息管理"),
                            "messages-square",
                            self.tab == Tab::Messages,
                            cx,
                            |s, w, c| s.navigate(Tab::Messages, w, c),
                        )
                        .when(self.messages.subscription.is_some(), |r| {
                            r.child(dot(GREEN))
                        }),
                    )
                    .child(
                        option(
                            "nav-learning",
                            tr("学习中心"),
                            "book-open",
                            false,
                            cx,
                            Desk::open_learning,
                        )
                        .when(matches!(self.tab, Tab::Console | Tab::Data), |r| {
                            r.child(muted("F1"))
                        }),
                    )
                    .child(separator())
                    .child(group_title(tr("运维管理")));
                for tab in OPS {
                    let (name, icon) = nav_item(tab);
                    card = card.child(option(
                        icon,
                        name,
                        icon,
                        self.tab == tab,
                        cx,
                        move |s, w, c| s.navigate(tab, w, c),
                    ));
                }
            }
            TopMenu::Settings => {
                use palette::Choice;
                card = card
                    .when(
                        self.learn.visible()
                            || self.tab == Tab::Home
                            || (self.tab == Tab::Settings && !self.connecting),
                        |v| {
                            v.right(self.nav_anchors.settings.offset())
                                .top(px(BAR_HEIGHT))
                        },
                    )
                    .when(
                        !self.learn.visible()
                            && self.tab != Tab::Home
                            && (self.tab != Tab::Settings || self.connecting),
                        |v| v.left(px(RAIL + 5.)).bottom(px(12.)),
                    )
                    .child(group_title(tr("外观主题")));
                for choice in [Choice::System, Choice::Light, Choice::Dark] {
                    card = card.child(option(
                        choice.key(),
                        choice.label(),
                        choice.icon(),
                        choice == self.theme,
                        cx,
                        move |s, w, c| s.change_theme(choice, w, c),
                    ));
                }
                card = card.child(separator()).child(group_title(tr("界面语言")));
                for (en, label) in [(false, "简体中文"), (true, "English")] {
                    card = card.child(option(
                        label,
                        label,
                        "languages",
                        desk_core::i18n::is_english() == en,
                        cx,
                        move |s, w, c| {
                            if desk_core::i18n::is_english() != en {
                                s.switch_language(w, c);
                            }
                        },
                    ));
                }
                card = card.child(separator()).child(
                    option(
                        "software-update",
                        if desk_core::i18n::is_english() {
                            "Software update"
                        } else {
                            "软件更新"
                        },
                        "refresh-cw",
                        false,
                        cx,
                        Desk::open_updates,
                    )
                    .when(self.updates.badge().is_some(), |r| r.child(dot(RED))),
                );
            }
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, _, c| {
                    s.top_menu = None;
                    c.stop_propagation();
                    c.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|s, _, _, c| {
                    s.top_menu = None;
                    c.stop_propagation();
                    c.notify();
                }),
            )
            .child(card)
    }

    pub(super) fn rail(&self, cx: &mut Cx) -> Div {
        let mut rail = col()
            .w(px(RAIL))
            .h_full()
            .flex_shrink_0()
            .items_center()
            .pt(px(RAIL_TOP))
            .pb_3()
            .gap(px(RAIL_GAP))
            .bg(palette::rgb(BG))
            .border_r_1()
            .border_color(palette::rgb(EDGE))
            .child(rail_item(
                "home",
                "house",
                tr("首页"),
                self.tab == Tab::Home,
                cx,
                Desk::go_home,
            ));
        if self.active.is_some() {
            for tab in PRIMARY {
                let (title, icon) = nav_item(tab);
                let pubsub = tab == Tab::Messages;
                let active = match tab {
                    Tab::Data => matches!(self.tab, Tab::Data | Tab::Console),
                    Tab::Messages => self.tab == tab && !self.messages.stream,
                    _ => self.tab == tab,
                };
                rail = rail.child(
                    rail_item(
                        icon,
                        icon,
                        if tab == Tab::Data {
                            tr("数据")
                        } else {
                            title
                        },
                        active,
                        cx,
                        move |s, w, c| {
                            if pubsub {
                                s.messages.stream = false;
                            }
                            s.navigate(tab, w, c)
                        },
                    )
                    .when(pubsub && self.messages.subscription.is_some(), |r| {
                        r.relative().child(dot(GREEN).absolute().right_1().top_1())
                    }),
                );
            }
            let extra = (!PRIMARY.contains(&self.tab) && self.tab != Tab::Console)
                || (self.tab == Tab::Messages && self.messages.stream)
                || self.top_menu == Some(TopMenu::More);
            rail = rail.child(rail_item(
                "nav-more",
                "ellipsis",
                tr("更多"),
                extra,
                cx,
                |s, w, c| s.show_top(TopMenu::More, w, c),
            ));
        }
        rail.child(spacer()).child(
            rail_item(
                "app-settings",
                "settings",
                tr("设置"),
                self.top_menu == Some(TopMenu::Settings),
                cx,
                |s, w, c| s.show_top(TopMenu::Settings, w, c),
            )
            .when(self.updates.badge().is_some(), |r| {
                r.relative().child(dot(RED).absolute().right_0().top_0())
            }),
        )
    }
    pub(super) fn home_bar(&self, window: &Window, cx: &mut Cx) -> impl IntoElement {
        let actions = row()
            .h_full()
            .flex_1()
            .pr_4()
            .gap_2()
            .child(brand_mark(window.scale_factor()))
            .when(self.tab == Tab::Settings, |r| {
                r.child(
                    clickable("back-to-connections", cx, Desk::go_home)
                        .ml_2()
                        .px_2()
                        .gap_2()
                        .h(px(29.))
                        .rounded_md()
                        .hover(|r| r.bg(palette::rgb(HOVER)))
                        .child(glyph("arrow-left", 15., MUTED))
                        .child(muted(tf!("返回连接列表", "Back to connections"))),
                )
            })
            .child(spacer())
            .when(
                self.tab == Tab::Home && self.sessions().any(|ws| ws.active.is_some()),
                |r| {
                    r.child(
                        clickable("resume", cx, |s, w, c| {
                            if let Some(uid) = s
                                .last_workspace
                                .filter(|id| s.parked.get(id).is_some_and(|ws| ws.active.is_some()))
                            {
                                s.activate_workspace(uid, w, c);
                            } else {
                                s.cycle_session(false, w, c);
                            }
                        })
                        .gap_2()
                        .h(px(29.))
                        .px_2()
                        .rounded_md()
                        .hover(|r| r.bg(palette::rgb(HOVER)))
                        .child(glyph("arrow-left", 14., MUTED))
                        .child(muted(tr("返回工作区"))),
                    )
                },
            )
            .child(
                clickable("learn", cx, Desk::open_learning)
                    .h(px(29.))
                    .px_2()
                    .gap_2()
                    .rounded_md()
                    .hover(|r| r.bg(palette::rgb(HOVER)))
                    .child(glyph("book-open", 15., MUTED))
                    .child(muted(tr("学习中心"))),
            )
            .child(self.settings_button(cx));
        TitleBar::new()
            .h(px(BAR_HEIGHT))
            .bg(palette::rgb(BG))
            .border_color(palette::rgb(BG))
            .child(actions)
    }
    pub(super) fn bar(&self, cx: &mut Cx) -> impl IntoElement {
        let mut bar = row()
            .flex_1()
            .min_w_0()
            .h_full()
            .pr_4()
            .pl(px(14.))
            .gap_2()
            .child(
                clickable("brand-home", cx, Desk::go_home)
                    .child(
                        label("RD")
                            .text_size(px(17.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(palette::rgb(BRAND)),
                    )
                    .tooltip(|w, c| Tooltip::new(tr("首页")).build(w, c)),
            )
            .child(divider());
        if let Some(p) = &self.active {
            let shortcut = if cfg!(target_os = "macos") {
                "⌘ ⇧ K"
            } else {
                "Ctrl Shift K"
            };
            let tip = tf!(
                "切换连接   {shortcut}\n{} · {}",
                "Switch connection   {shortcut}\n{} · {}",
                p.name,
                p.address
            );
            bar = bar
                .child(
                    self.nav_anchors
                        .connection
                        .wrap(
                            clickable("switch-connection", cx, |s, w, c| s.open_switcher(w, c))
                                .flex_shrink(1.)
                                .min_w_0()
                                .max_w(px(264.))
                                .h(px(28.))
                                .px_2()
                                .gap(px(7.))
                                .rounded_md()
                                .bg(palette::rgb(if self.connection_menu {
                                    SELECT
                                } else {
                                    CTRL
                                }))
                                .hover(|r| r.bg(palette::rgb(HOVER)))
                                .child(dot(GREEN))
                                .child(label(preview(&p.name, 60)).text_size(px(12.)).truncate())
                                .child(glyph("chevron-down", 12., MUTED))
                                .when(!self.connection_menu, |r| {
                                    r.tooltip(move |w, c| Tooltip::new(tip.clone()).build(w, c))
                                }),
                            true,
                        )
                        .flex_shrink(1.),
                )
                .child(
                    self.nav_anchors
                        .db
                        .wrap(self.db_badge(p, cx), true)
                        .ml_1()
                        .flex_shrink_0(),
                )
                .child(spacer())
                .when(self.active.is_some() && self.history.len() == 1, |r| {
                    let Some(sample) = self
                        .history
                        .values()
                        .next()
                        .and_then(|h| h.back())
                        .filter(|m| m.error.is_empty())
                    else {
                        return r;
                    };
                    let mut r = r;
                    for (icon, value, title, page) in [
                        (
                            "activity",
                            tf!("{} 命令/秒", "{} ops/s", sample.ops),
                            tr("实时监控"),
                            None,
                        ),
                        (
                            "memory-stick",
                            super::operations_view::bytes(sample.memory),
                            tr("内存分析"),
                            Some(operations::Page::Memory),
                        ),
                        (
                            "users",
                            sample.clients.to_string(),
                            tr("客户端管理"),
                            Some(operations::Page::Clients),
                        ),
                    ] {
                        r = r.child(
                            clickable(format!("top-{icon}"), cx, move |s, w, c| {
                                if let Some(page) = page {
                                    s.open_ops(page, w, c)
                                } else {
                                    s.tab = Tab::Monitor
                                }
                            })
                            .tooltip(move |w, c| Tooltip::new(title).build(w, c))
                            .gap_1()
                            .px_1()
                            .h(px(23.))
                            .rounded_md()
                            .hover(|r| r.bg(palette::rgb(HOVER)))
                            .child(glyph(icon, 13., MUTED))
                            .child(value),
                        );
                    }
                    r
                })
                .when(p.production, |r| {
                    r.child(
                        clickable("lock", cx, |s, _, _| {
                            if s.locked {
                                s.confirm = Some(Confirm::Unlock)
                            } else {
                                s.send(Req::Lock(true))
                            }
                        })
                        .gap_1()
                        .ml_3()
                        .rounded_md()
                        .px_2()
                        .h(px(26.))
                        .bg(rgba(0xf6976d1a))
                        .text_color(palette::rgb(AMBER))
                        .text_size(px(12.))
                        .child(glyph(
                            if self.locked { "lock" } else { "lock-open" },
                            13.,
                            AMBER,
                        ))
                        .child(if self.locked {
                            tr("生产只读")
                        } else {
                            tr("重新锁定")
                        }),
                    )
                });
        }
        let home = self.active.is_none();
        TitleBar::new()
            .pl(px(if cfg!(target_os = "macos") { 72. } else { 0. }))
            .h(px(if home { 58. } else { BAR_HEIGHT }))
            .bg(palette::rgb(if home { BG } else { PANEL }))
            .border_color(palette::rgb(if home { BG } else { EDGE }))
            .child(bar)
    }
    pub(crate) fn reveal_key(&mut self, w: &mut Window, c: &mut Cx) {
        let db = &mut self.live.database;
        let Some(key) = db.page.key.as_deref() else {
            return;
        };
        match db.keys.reveal(key) {
            Ok(i) => {
                self.open_section(library::Section::Keys, 0, w, c);
                self.key_scroll.scroll_to_item(i, ScrollStrategy::Center);
                c.notify();
            }
            Err(message) => self.fail(message),
        }
    }

    fn key_toolbar(&self, cx: &mut Cx) -> Div {
        row()
            .px(px(8.))
            .h(px(39.))
            .mb_1()
            .border_b_1()
            .border_color(palette::rgb(EDGE))
            .flex_shrink_0()
            .child(self.shelf_tabs(cx))
            .when(self.shelf.section == library::Section::Keys, |r| {
                use key_ops::MenuAction;
                let tree = self.keys.layout() == key_tree::Layout::Tree;
                let filtered = self.search.filter != Default::default();
                r.child(
                    tool(
                        "filter-keys",
                        "funnel",
                        tr("高级筛选 · 类型与剩余时间"),
                        if filtered { BLUE } else { MUTED },
                        cx,
                        Desk::show_filters,
                    )
                    .size(px(25.))
                    .when(filtered, |r| r.bg(palette::rgb(SELECT))),
                )
                .child(
                    tool(
                        "toggle-layout",
                        if tree { "list" } else { "folder" },
                        if tree { tr("平铺") } else { tr("目录") },
                        MUTED,
                        cx,
                        move |s, w, c| {
                            s.menu_action(
                                if tree {
                                    MenuAction::FlatView
                                } else {
                                    MenuAction::TreeView
                                },
                                vec![],
                                w,
                                c,
                            )
                        },
                    )
                    .size(px(26.)),
                )
            })
            .child(self.popup_button(PopupKind::Browser, "list-actions", tr("列表操作"), cx))
    }

    fn key_search(&self, cx: &mut Cx) -> Div {
        let browsing = self.shelf.section == library::Section::Keys;
        let field = if browsing {
            &self.pattern
        } else {
            &self.shelf.filter
        };
        let search = Input::new(field)
            .h(px(33.))
            .text_size(px(12.))
            .cleanable(true)
            .prefix(glyph("search", 15., MUTED))
            .suffix(
                clickable("browser-quick-open", cx, Desk::open_quick)
                    .px_1()
                    .rounded_md()
                    .bg(palette::rgb(CTRL))
                    .child(muted(if cfg!(target_os = "macos") {
                        "⌘P"
                    } else {
                        "Ctrl P"
                    }))
                    .tooltip(|w, c| Tooltip::new(super::lookup::quick_open_hint()).build(w, c)),
            );
        row()
            .px(px(9.))
            .pt(px(5.))
            .h(px(41.))
            .gap_1()
            .flex_shrink_0()
            .child(
                div()
                    .id("key-search-field")
                    .flex_1()
                    .min_w_0()
                    .when(browsing, |r| {
                        r.on_click(cx.listener(|s, _, w, c| {
                            if s.pattern.focus_handle(c).is_focused(w)
                                && s.quick.is_none()
                                && s.tools.sheet.is_none()
                            {
                                s.tools.show_searches = !s.shelf.library.searches.is_empty();
                                c.notify();
                            }
                        }))
                    })
                    .child(search),
            )
            .child(
                tool(
                    "reload",
                    "refresh-cw",
                    tr("刷新列表"),
                    MUTED,
                    cx,
                    |s, _, _| s.refresh_keys(),
                )
                .size(px(26.)),
            )
            .child(
                btn("create", "", true, cx, |s, w, c| {
                    s.intent(Intent::New(String::new()), w, c)
                })
                .size(px(26.))
                .px_0()
                .child(glyph("plus", 16., 0xffffff))
                .tooltip(|w, c| Tooltip::new(tr("新建 Key")).build(w, c)),
            )
    }

    fn key_cell(&self, i: usize, cx: &mut Cx) -> Stateful<Div> {
        let entry = &self.keys.rows()[i];
        let indent = entry.depth.min(5) as f32 * 16.;
        let name = if !self.keys.key(entry).is_empty() && self.keys.label(entry).is_empty() {
            tr("(空段)").into()
        } else {
            display_key(self.keys.label(entry))
        };
        let folder = entry.count > 0;
        let target = if folder {
            self.keys.prefix(entry)
        } else {
            self.keys.key(entry)
        }
        .to_vec();
        let check = target.clone();
        let line = row()
            .id(("key-row", i))
            .group("key-row")
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, e: &MouseDownEvent, w, c| {
                    s.open_popup(
                        target.clone(),
                        if folder {
                            PopupKind::Folder
                        } else {
                            PopupKind::Key
                        },
                        e.position,
                        w,
                        c,
                    )
                }),
            )
            .w_full()
            .h(px(33.))
            .rounded(px(6.))
            .pl(px(8. + indent))
            .pr_2()
            .gap(px(7.))
            .cursor_pointer()
            .relative()
            .when(entry.depth > 0, |r| {
                r.child(
                    div()
                        .absolute()
                        .left(px(indent - 2.))
                        .top_0()
                        .bottom_0()
                        .w(px(1.))
                        .bg(palette::rgb(LINE)),
                )
            });
        let line = line.when(self.tools.selecting, |line| {
            let members = self.keys.members(entry);
            let count = members
                .iter()
                .filter(|k| self.tools.selected.contains(*k))
                .count();
            let icon = if count == 0 {
                "square"
            } else if count == members.len() {
                "square-check"
            } else {
                "square-minus"
            };
            let mark = glyph(icon, 16., if count == 0 { MUTED } else { BLUE });
            if folder {
                line.child(
                    clickable(format!("select-folder-{i}"), cx, move |s, _, c| {
                        c.stop_propagation();
                        if let Some(row) = s.live.database.keys.rows().get(i)
                            && row.count > 0
                            && s.live.database.keys.prefix(row) == check
                        {
                            s.live
                                .database
                                .tools
                                .toggle(s.live.database.keys.members(row));
                        }
                    })
                    .size(px(19.))
                    .justify_center()
                    .child(mark),
                )
            } else {
                line.child(mark)
            }
        });
        let active = self
            .page
            .doc
            .as_ref()
            .filter(|_| self.page.new_key.is_none());
        if entry.count > 0 {
            let prefix = self.keys.prefix(entry).to_vec();
            let selected = active.is_some_and(|d| d.key.starts_with(&prefix));
            let tip = tf!(
                "{}  ·  已加载 {} 个 Key",
                "{}  ·  {} keys loaded",
                display_key(&prefix),
                entry.count
            );
            let open = entry.open;
            return line
                .when(selected && !open, |r| r.bg(palette::rgb(PICK)))
                .hover(|r| r.bg(palette::rgb(CTRL)))
                .child(glyph(
                    if open {
                        "chevron-down"
                    } else {
                        "chevron-right"
                    },
                    13.,
                    MUTED,
                ))
                .child(glyph(
                    if open { "folder-open" } else { "folder" },
                    15.,
                    if selected { BRAND } else { 0x94a7c5 },
                ))
                .child(
                    mono(name)
                        .flex_1()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(palette::rgb(if selected { BRAND } else { FG })),
                )
                .when(
                    self.shelf
                        .library
                        .favorites
                        .contains(&Item::Folder(prefix.clone())),
                    |r| r.child(glyph("star-fill", 12., AMBER)),
                )
                .child(
                    muted(entry.count.to_string())
                        .text_size(px(11.))
                        .flex_shrink_0(),
                )
                .tooltip(move |w, c| Tooltip::new(tip.clone()).build(w, c))
                .on_click(cx.listener(move |s, _, _, c| {
                    s.keys.toggle(&prefix);
                    if !open
                        && std::str::from_utf8(&prefix)
                            .is_ok_and(|t| !t.chars().any(char::is_control))
                    {
                        s.record(Item::Folder(prefix.clone()));
                    }
                    c.notify();
                }));
        }
        let key = self.keys.key(entry).to_vec();
        let selected = if self.tools.selecting {
            self.tools.selected.contains(&key)
        } else {
            active.is_some_and(|d| d.key == key)
        };
        let tip = format!(
            "{} · {}",
            type_style(self.keys.kind(&key)).0,
            display_key(&key)
        );
        let item = Item::Key(key.clone());
        let starred = self.shelf.library.favorites.contains(&item);
        line.when(selected, |r| {
            r.bg(palette::rgb(SELECT)).child(
                div()
                    .absolute()
                    .left_0()
                    .h(px(16.))
                    .w(px(3.))
                    .rounded_r_md()
                    .bg(palette::rgb(BLUE)),
            )
        })
        .when(!selected, |r| r.hover(|r| r.bg(palette::rgb(CTRL))))
        .child(
            type_badge(self.keys.kind(&key))
                .text_size(px(10.))
                .w(px(46.)),
        )
        .child(
            mono(name)
                .text_size(px(12.))
                .text_color(palette::rgb(if selected { BLUE } else { 0xc8d1e1 }))
                .truncate()
                .flex_1(),
        )
        .when_some(self.keys.stats.get(&key), |mut r, (stats, at)| {
            if self.keys.layout() == key_tree::Layout::Flat
                && let Some(ms) = stats.ttl_ms
            {
                let seconds = ms.saturating_sub(at.elapsed().as_millis() as i64).max(0) / 1000;
                let text = match ms {
                    -1 => tr("永久").to_string(),
                    -2 => "—".into(),
                    _ if seconds >= 86400 => format!("{}d", seconds / 86400),
                    _ if seconds >= 3600 => format!("{}h {}m", seconds / 3600, seconds % 3600 / 60),
                    _ => format!("{seconds}s"),
                };
                r = r.child(muted(text).text_size(px(11.)).flex_shrink_0());
            }
            if let Some(bytes) = stats.memory {
                r = r.child(
                    muted(super::operations_view::bytes(bytes))
                        .text_size(px(11.))
                        .flex_shrink_0(),
                );
            }
            r
        })
        .when(starred, |r| r.child(glyph("star-fill", 12., AMBER)))
        .when(!selected && !self.tools.selecting, |r| {
            if let Some(page) = self
                .background
                .values()
                .find(|p| p.key.as_deref() == Some(key.as_slice()))
            {
                r.child(
                    dot(if page.background_dirty { AMBER } else { BLUE })
                        .size(px(6.))
                        .flex_shrink_0(),
                )
            } else {
                r
            }
        })
        .when(!self.tools.selecting, |r| {
            let target = key.clone();
            r.child(
                row()
                    .absolute()
                    .right_1()
                    .top(px(4.))
                    .rounded_md()
                    .bg(palette::rgb(if selected { SELECT } else { CTRL }))
                    .invisible()
                    .group_hover("key-row", |v| v.visible())
                    .child(
                        tool(
                            "favorite-key",
                            if starred { "star-fill" } else { "star" },
                            if starred {
                                tr("取消收藏")
                            } else {
                                tr("添加到收藏")
                            },
                            if starred { AMBER } else { MUTED },
                            cx,
                            move |s, _, c| {
                                c.stop_propagation();
                                s.favorite(item.clone())
                            },
                        )
                        .size(px(24.)),
                    )
                    .child(
                        tool(
                            "key-options",
                            "ellipsis",
                            tr("更多"),
                            MUTED,
                            cx,
                            move |s, w, c| {
                                c.stop_propagation();
                                s.open_popup(
                                    target.clone(),
                                    PopupKind::Key,
                                    w.mouse_position(),
                                    w,
                                    c,
                                )
                            },
                        )
                        .size(px(24.)),
                    ),
            )
        })
        .tooltip(move |w, c| Tooltip::new(tip.clone()).build(w, c))
        .on_click(cx.listener(move |s, event: &ClickEvent, w, c| {
            let mods = event.modifiers();
            if s.tools.selecting || mods.secondary(c) || mods.shift {
                w.focus(&s.focus, c);
                if mods.shift && !s.tools.selecting {
                    s.tools.anchor = s.page.key.clone();
                }
                s.live
                    .database
                    .tools
                    .select_key(&s.live.database.keys, &key, mods.shift);
                c.notify();
            } else {
                s.intent(Intent::Key(key.clone()), w, c)
            }
        }))
    }

    fn recent_patterns(&self, cx: &mut Cx) -> Stateful<Div> {
        let entries = &self.shelf.library.searches;
        let mut list = col()
            .id("recent-patterns")
            .max_h(px(138.))
            .overflow_y_scroll();
        for (i, item) in entries.iter().enumerate() {
            let query = item.clone();
            list = list.child(
                clickable(format!("pattern-{i}"), cx, move |s, w, c| {
                    set(&s.pattern, query.clone(), w, c);
                    s.submit_search(c);
                    w.focus(&s.focus, c);
                })
                .h(px(27.))
                .px_2()
                .gap_2()
                .rounded_md()
                .hover(|h| h.bg(palette::rgb(HOVER)))
                .child(glyph("rotate-ccw-clock", 12., MUTED))
                .child(mono(item.clone()).flex_1().truncate().text_size(px(12.))),
            );
        }
        col()
            .id("key-history-popup")
            .absolute()
            .left(px(9.))
            .right(px(9.))
            .top(px(40.))
            .occlude()
            .shadow_lg()
            .on_mouse_down_out(cx.listener(|s, _, _, c| {
                s.tools.show_searches = false;
                c.notify()
            }))
            .p_1()
            .rounded_md()
            .bg(palette::rgb(PANEL))
            .border_1()
            .border_color(palette::rgb(EDGE))
            .child(
                row()
                    .px_2()
                    .h(px(26.))
                    .child(muted(tr("最近搜索")))
                    .child(spacer())
                    .child(
                        clickable("erase-searches", cx, |s, _, _| {
                            s.shelf.library.searches.clear();
                            s.persist_library();
                            s.tools.show_searches = false;
                        })
                        .child(muted(tr("清空")).text_color(palette::rgb(BLUE))),
                    ),
            )
            .child(list)
            .child(
                muted(tr("包含匹配 · = 精确 · * 通配"))
                    .px_2()
                    .py_1()
                    .text_size(px(11.)),
            )
    }
    pub(super) fn key_list(&self, cx: &mut Cx) -> Div {
        let browsing = self.shelf.section == library::Section::Keys;
        let mut list = col()
            .relative()
            .size_full()
            .bg(palette::rgb(BG))
            .border_r_1()
            .border_color(palette::rgb(EDGE))
            .child(self.key_search(cx))
            .child(self.key_toolbar(cx));
        if !browsing {
            return list.child(self.library_panel(cx));
        }
        let filtered = self.search.filter != Default::default();
        list = list
            .when(
                self.search
                    .has_pending_input(&self.pattern.read(cx).value()),
                |r| {
                    let applied = match self.search.query.as_str() {
                        "" | "*" => tr("全部 Key").to_owned(),
                        text => preview(text, 80),
                    };
                    r.child(
                        row()
                            .mx_3()
                            .mt_1()
                            .gap_2()
                            .flex_shrink_0()
                            .child(
                                muted(tr("待搜索"))
                                    .text_color(palette::rgb(AMBER))
                                    .flex_shrink_0(),
                            )
                            .child(
                                muted(tf!("当前 · {applied}", "Current · {applied}"))
                                    .truncate()
                                    .flex_1(),
                            )
                            .child(
                                tool(
                                    "find",
                                    "corner-down-left",
                                    tr("回车搜索 · 默认包含匹配，= 精确匹配，支持 * 和 ?"),
                                    BLUE,
                                    cx,
                                    |s, _, c| s.submit_search(c),
                                )
                                .size(px(22.)),
                            )
                            .child(
                                clickable("restore-key-search", cx, |s, w, c| {
                                    set(&s.pattern, s.search.query.clone(), w, c);
                                    w.focus(&s.focus, c);
                                })
                                .h(px(22.))
                                .px_1()
                                .rounded_md()
                                .hover(|r| r.bg(palette::rgb(HOVER)))
                                .text_size(px(12.))
                                .text_color(palette::rgb(BLUE))
                                .child(tr("还原"))
                                .tooltip(|w, c| Tooltip::new(tr("还原上次搜索内容")).build(w, c)),
                            ),
                    )
                },
            )
            .when(filtered, |r| r.child(self.filter_summary(cx)))
            .when(self.tools.selecting, |r| {
                r.child(self.selection_toolbar(cx))
            });
        let n = self.keys.rows().len();
        let cells = uniform_list(
            ("keys", self.uid as usize),
            n,
            cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                s.keys.visible = range.clone();
                range.map(|i| s.key_cell(i, cx)).collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.key_scroll)
        .flex_1()
        .w_full();
        if n > 0 {
            list = list.child(col().flex_1().px(px(8.)).child(cells));
        } else {
            list = list
                .child(
                    col()
                        .items_center()
                        .mt_6()
                        .gap_3()
                        .child(glyph("search", 21., MUTED))
                        .child(muted(if self.reads.scan.is_some() {
                            tr("正在查找…")
                        } else if self.next.is_some() || !self.warning.is_empty() {
                            tr("当前批次没有匹配项")
                        } else if matches!(self.search.query.as_str(), "" | "*")
                            && self.search.filter == Default::default()
                        {
                            tr("当前数据库为空")
                        } else {
                            tr("没有符合条件的 Key")
                        })),
                )
                .child(spacer());
        }
        if self.reads.scan.is_some() {
            list = list.child(
                btn(
                    "pause",
                    if self.search.literal().is_some() {
                        tr("取消查找")
                    } else {
                        tr("暂停扫描")
                    },
                    false,
                    cx,
                    |s, _, _| {
                        s.reads.scan = None;
                        s.worker.pause_scan();
                        s.note(tf!(
                            "已暂停 · 保留 {} 个 Key",
                            "Paused · {} keys kept",
                            s.keys.len()
                        ))
                    },
                )
                .m_3(),
            );
        } else if let Some(cursor) = &self.next {
            let page = cursor.clone();
            list = list.child(
                btn("more", tr("继续扫描"), false, cx, move |s, _, _| {
                    if s.next.is_some() && s.reads.scan.is_none() {
                        s.send(s.search.scan(page.clone()))
                    }
                })
                .m_3(),
            )
        }
        if self.tools.selecting && !self.tools.selected.is_empty() {
            list = list.child(self.selection_footer(cx));
        }
        list.when(
            self.tools.show_searches && !self.shelf.library.searches.is_empty(),
            |r| r.child(self.recent_patterns(cx)),
        )
    }
    pub(super) fn footer(&self, cx: &mut Cx) -> Div {
        let mut bar = row()
            .h(px(34.))
            .flex_shrink_0()
            .bg(palette::rgb(PANEL))
            .border_t_1()
            .border_color(palette::rgb(EDGE))
            .px(px(15.))
            .gap(px(11.))
            .text_size(px(11.))
            .text_color(palette::rgb(MUTED));
        if let Some(p) = &self.active {
            bar = bar
                .when(
                    matches!(self.tab, Tab::Data | Tab::Console | Tab::Journal),
                    |r| {
                        r.child(self.dock_button(Dock::Console, cx))
                            .child(self.dock_button(Dock::Journal, cx))
                            .child(divider())
                    },
                )
                .child(dot(GREEN))
                .child(tr("已连接"))
                .child(divider())
                .child(mono(preview(&p.address, 38)).truncate())
                .child(format!("DB {}", p.db))
                .child(divider());
        } else if self.tab == Tab::Home {
            bar = bar.child(tr("连接管理")).child(divider());
        }
        let form_error = self.err && self.tab == Tab::Settings && !self.connecting;
        bar.child(
            div()
                .flex_1()
                .truncate()
                .when(self.err && !form_error, |r| r.text_color(palette::rgb(RED)))
                .child(if form_error {
                    tr("连接设置").into()
                } else {
                    preview(&self.status, 200)
                }),
        )
        .when(self.busy > 0 || self.catalog_pending.is_some(), |r| {
            r.child(tr("处理中…"))
        })
        .when_some(self.storage_error.as_ref(), |r, e| {
            r.child(
                muted(preview(e, 45))
                    .truncate()
                    .text_color(palette::rgb(AMBER)),
            )
        })
        .child(
            clickable("footer-update", cx, Desk::open_updates)
                .gap_2()
                .hover(|r| r.text_color(palette::rgb(BLUE)))
                .child(format!("{APP_NAME}   {}", env!("CARGO_PKG_VERSION")))
                .when_some(self.updates.badge(), |r, text| r.child(badge(text, BLUE))),
        )
    }
}
