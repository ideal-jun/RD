use super::*;
use crate::key_tree::Layout;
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

pub(super) const BAR_HEIGHT: f32 = 46.;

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
    more: NavAnchor,
    settings: NavAnchor,
    pub(super) connection: NavAnchor,
    pub(super) db: NavAnchor,
}

const PRIMARY: [Tab; 3] = [Tab::Data, Tab::Console, Tab::Monitor];
const OPS: [Tab; 3] = [Tab::Slow, Tab::Operations, Tab::Journal];

fn nav_item(tab: Tab) -> (&'static str, &'static str) {
    match tab {
        Tab::Data => (tr("数据浏览"), "database"),
        Tab::Console => (tr("控制台"), "square-terminal"),
        Tab::Monitor => (tr("监控"), "activity"),
        Tab::Messages => (tr("消息管理"), "messages-square"),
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
                .when(on, |r| r.bg(palette::rgb(SELECT))),
                false,
            )
            .flex_shrink_0()
    }

    pub(super) fn top_picker(&self, menu: TopMenu, cx: &mut Cx) -> Div {
        let mut card = col()
            .absolute()
            .top(px(BAR_HEIGHT))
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
                let (title, icon) = nav_item(Tab::Messages);
                card = card
                    .left(self.nav_anchors.more.offset())
                    .child(group_title(tr("开发工具")))
                    .child(
                        option(
                            "nav-messages",
                            title,
                            icon,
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
                    .right(self.nav_anchors.settings.offset())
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

    pub(super) fn bar(&self, window: &Window, cx: &mut Cx) -> impl IntoElement {
        let production = self.active.as_ref().is_some_and(|p| p.production);
        let compact = window.viewport_size().width < px(if production { 1110. } else { 1000. });
        let mut bar = row()
            .flex_1()
            .h_full()
            .pr_3()
            .pl(px(10.))
            .gap(px(3.))
            .child(
                row()
                    .pr_2()
                    .flex_shrink_0()
                    .child(brand_mark(window.scale_factor())),
            );
        if self.tab != Tab::Home {
            let hint = if self.active.is_some() || self.connecting {
                tr("返回首页，保持连接")
            } else {
                tr("返回首页")
            };
            bar = bar.child(tool("back-home", "house", hint, MUTED, cx, Desk::go_home));
        }
        if let Some(p) = &self.active {
            bar = bar.child(divider().mx_2());
            for tab in PRIMARY {
                let (title, icon) = nav_item(tab);
                let on = self.tab == tab;
                let color = if on { BLUE } else { MUTED };
                bar = bar.child(
                    clickable(icon, cx, move |s, w, c| s.navigate(tab, w, c))
                        .h(px(30.))
                        .px(px(9.))
                        .gap(px(6.))
                        .rounded_md()
                        .text_color(palette::rgb(color))
                        .when(on, |r| {
                            r.bg(palette::rgb(SELECT)).font_weight(FontWeight::MEDIUM)
                        })
                        .when(!on, |r| r.hover(|s| s.bg(palette::rgb(CTRL))))
                        .child(glyph(icon, 15., color))
                        .when(!compact || on, |r| r.child(title))
                        .when(compact && !on, |r| {
                            r.tooltip(move |w, c| Tooltip::new(title).build(w, c))
                        }),
                );
            }
            let extra = self.tab == Tab::Messages || OPS.contains(&self.tab);
            let on = extra || self.top_menu == Some(TopMenu::More);
            let color = if on { BLUE } else { MUTED };
            let (name, icon) = nav_item(self.tab);
            let more = clickable("nav-more", cx, |s, w, c| s.show_top(TopMenu::More, w, c))
                .h(px(30.))
                .px_2()
                .gap(px(6.))
                .rounded_md()
                .text_color(palette::rgb(color))
                .when(on, |r| r.bg(palette::rgb(SELECT)))
                .when(!on, |r| r.hover(|s| s.bg(palette::rgb(CTRL))))
                .when(extra, |r| r.child(glyph(icon, 15., color)))
                .child(if extra { name } else { tr("更多") })
                .when(self.messages.subscription.is_some(), |r| {
                    r.child(dot(GREEN))
                })
                .child(glyph("chevron-down", 12., color));
            bar = bar.child(self.nav_anchors.more.wrap(more, true).flex_shrink_0());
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
                .child(spacer())
                .child(
                    self.nav_anchors
                        .connection
                        .wrap(
                            clickable("switch-connection", cx, |s, w, c| s.open_switcher(w, c))
                                .flex_shrink(1.)
                                .min_w_0()
                                .max_w(px(if compact { 136. } else { 182. }))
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
                            false,
                        )
                        .flex_shrink(1.),
                )
                .child(
                    self.nav_anchors
                        .db
                        .wrap(self.db_badge(p, cx), false)
                        .ml_1()
                        .flex_shrink_0(),
                )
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
        } else {
            bar = bar.child(spacer());
        }
        if self.tab == Tab::Home {
            bar = bar
                .child(
                    clickable("open-learning", cx, Desk::open_learning)
                        .h(px(30.))
                        .px_3()
                        .gap_2()
                        .rounded_md()
                        .text_color(palette::rgb(BLUE))
                        .hover(|r| r.bg(palette::rgb(CTRL)))
                        .child(glyph("book-open", 16., BLUE))
                        .child(tr("学习中心"))
                        .tooltip(|w, c| Tooltip::new(tr("离线查阅命令与练习 · F1")).build(w, c)),
                )
                .child(divider().mx_1());
        }
        bar = bar.child(self.settings_button(cx).ml_1());
        TitleBar::new()
            .h(px(BAR_HEIGHT))
            .bg(palette::rgb(PANEL))
            .border_color(palette::rgb(EDGE))
            .child(bar)
    }
    pub(super) fn reveal_key(&mut self, w: &mut Window, c: &mut Cx) {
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
        let tree = self.keys.layout() == Layout::Tree;
        row()
            .px(px(12.))
            .h(px(42.))
            .flex_shrink_0()
            .child(
                segments()
                    .child(segment("tree-mode", tr("目录"), tree, cx, |s, _, _| {
                        s.keys.set_layout(Layout::Tree)
                    }))
                    .child(segment("flat-mode", tr("平铺"), !tree, cx, |s, _, _| {
                        s.keys.set_layout(Layout::Flat)
                    })),
            )
            .child(spacer())
            .when(tree, |r| {
                r.child(tool(
                    "open-folders",
                    "unfold-vertical",
                    tr("全部展开"),
                    MUTED,
                    cx,
                    |s, _, _| s.keys.expand(true),
                ))
                .child(tool(
                    "close-folders",
                    "fold-vertical",
                    tr("全部折叠"),
                    MUTED,
                    cx,
                    |s, _, _| s.keys.expand(false),
                ))
            })
            .child(tool(
                "sort",
                if self.keys.descending() {
                    "arrow-down-z-a"
                } else {
                    "arrow-down-a-z"
                },
                tr("反转名称排序"),
                MUTED,
                cx,
                |s, _, _| s.keys.reverse(),
            ))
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
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |s, e: &MouseDownEvent, w, c| {
                    s.open_popup(target.clone(), folder, e.position, w, c)
                }),
            )
            .w_full()
            .h(px(31.))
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
                .when(selected && !open, |r| r.bg(palette::rgb(SELECT)))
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
                    if selected { BLUE } else { 0x94a7c5 },
                ))
                .child(
                    mono(name)
                        .flex_1()
                        .truncate()
                        .text_size(px(12.))
                        .text_color(palette::rgb(if selected { BLUE } else { FG })),
                )
                .when(
                    self.shelf
                        .library
                        .favorites
                        .contains(&Item::Folder(prefix.clone())),
                    |r| r.child(glyph("star-fill", 12., AMBER)),
                )
                .child(
                    row()
                        .min_w(px(22.))
                        .h(px(18.))
                        .px(px(5.))
                        .rounded(px(5.))
                        .justify_center()
                        .bg(palette::rgb(if selected { SELECT } else { CTRL }))
                        .text_size(px(11.))
                        .text_color(palette::rgb(if selected { BLUE } else { 0xabb6ca }))
                        .child(entry.count.to_string()),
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
        let tip = if key.is_empty() {
            tr("(空 Key)").into()
        } else {
            display_key(&key)
        };
        line.when(selected, |r| {
            r.bg(palette::rgb(SELECT)).child(
                div()
                    .absolute()
                    .left_0()
                    .h(px(16.))
                    .w(px(3.))
                    .rounded_r_md()
                    .bg(palette::rgb(0x80aaff)),
            )
        })
        .when(!selected, |r| r.hover(|r| r.bg(palette::rgb(CTRL))))
        .child(type_badge(self.keys.kind(&key)))
        .child(
            mono(name)
                .text_size(px(12.))
                .text_color(palette::rgb(if selected { 0xf5f8ff } else { 0xc8d1e1 }))
                .truncate()
                .flex_1(),
        )
        .when(
            self.shelf
                .library
                .favorites
                .contains(&Item::Key(key.clone())),
            |r| r.child(glyph("star-fill", 12., AMBER)),
        )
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
        .when(selected && !self.tools.selecting, |r| {
            r.child(glyph("chevron-right", 13., BLUE))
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

    fn recent_patterns(&self, cx: &mut Cx) -> Div {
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
            .mx_3()
            .mt_1()
            .p_1()
            .rounded_md()
            .bg(palette::rgb(PANEL))
            .border_1()
            .border_color(palette::rgb(EDGE))
            .child(
                row()
                    .px_2()
                    .h(px(26.))
                    .child(muted(if entries.is_empty() {
                        tr("暂无搜索记录")
                    } else {
                        tr("最近搜索")
                    }))
                    .child(spacer())
                    .when(!entries.is_empty(), |r| {
                        r.child(
                            clickable("erase-searches", cx, |s, _, _| {
                                s.shelf.library.searches.clear();
                                s.persist_library();
                                s.tools.show_searches = false;
                            })
                            .child(muted(tr("清空")).text_color(palette::rgb(BLUE))),
                        )
                    }),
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
        let mut list = col()
            .size_full()
            .bg(palette::rgb(0x181b22))
            .border_r_1()
            .border_color(palette::rgb(EDGE))
            .child(
                row()
                    .h(px(46.))
                    .px(px(14.))
                    .gap_1()
                    .flex_shrink_0()
                    .child(label(tr("键浏览器")).flex_shrink_0())
                    .child(
                        muted(format!("{}", self.keys.len()))
                            .truncate()
                            .text_size(px(11.))
                            .ml_1(),
                    )
                    .child(spacer())
                    .child(tool(
                        "quick-open",
                        "search",
                        if cfg!(target_os = "macos") {
                            tr("快速打开 Key · ⌘P")
                        } else {
                            tr("快速打开 Key · Ctrl+P")
                        },
                        MUTED,
                        cx,
                        |s, w, c| s.open_quick(w, c),
                    ))
                    .child(tool(
                        "reload",
                        "refresh-cw",
                        tr("刷新列表"),
                        MUTED,
                        cx,
                        |s, w, c| {
                            s.open_section(library::Section::Keys, 0, w, c);
                            s.refresh_keys()
                        },
                    ))
                    .child(
                        btn("create", "", false, cx, |s, w, c| {
                            s.intent(Intent::New(String::new()), w, c)
                        })
                        .px_2()
                        .h(px(27.))
                        .child(glyph("plus", 13., FG))
                        .child(tr("新建 Key")),
                    ),
            )
            .child(self.shelf_tabs(cx));
        if self.shelf.section != library::Section::Keys {
            return list.child(self.library_panel(cx));
        }
        list = list
            .child(
                div().px(px(14.)).child(
                    Input::new(&self.pattern)
                        .text_size(px(12.))
                        .cleanable(true)
                        .prefix(glyph("search", 14., MUTED))
                        .suffix(
                            row()
                                .gap_1()
                                .child(
                                    tool(
                                        "search-history",
                                        "rotate-ccw-clock",
                                        tr("最近搜索"),
                                        if self.tools.show_searches {
                                            BLUE
                                        } else {
                                            MUTED
                                        },
                                        cx,
                                        |s, _, _| {
                                            s.tools.show_searches = !s.tools.show_searches;
                                        },
                                    )
                                    .size(px(18.)),
                                )
                                .child(
                                    tool(
                                        "find",
                                        "corner-down-left",
                                        tr("回车搜索 · 默认包含匹配，= 精确匹配，支持 * 和 ?"),
                                        MUTED,
                                        cx,
                                        |s, w, c| {
                                            s.open_section(library::Section::Keys, 0, w, c);
                                            s.submit_search(c)
                                        },
                                    )
                                    .size(px(18.)),
                                ),
                        ),
                ),
            )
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
            .when(self.tools.show_searches, |r| {
                r.child(self.recent_patterns(cx))
            })
            .child(self.data_toolbar(cx))
            .when(self.search.filter != Default::default(), |r| {
                r.child(self.filter_summary(cx))
            })
            .child(self.key_toolbar(cx));
        let n = self.keys.rows().len();
        let cells = uniform_list(
            ("keys", self.uid as usize),
            n,
            cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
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
        if self.tools.selecting {
            list = list.child(self.selection_footer(cx));
        }
        list
    }
    pub(super) fn footer(&self, cx: &mut Cx) -> Div {
        let mut bar = row()
            .h(px(30.))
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
                    clickable(format!("footer-{icon}"), cx, move |s, w, c| {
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
            r.child(divider())
        })
        .child(format!("{APP_NAME}   {}", env!("CARGO_PKG_VERSION")))
    }
}
