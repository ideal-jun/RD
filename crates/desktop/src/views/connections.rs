//! The home page and the title bar share one catalog and the same open action.
use super::*;
use desk_core::i18n::tr;
use desk_core::tf;

#[derive(Default, Clone, Copy, PartialEq, Eq)]
enum Scope {
    #[default]
    All,
    Favorites,
    Online,
}

#[derive(Default)]
pub(crate) struct ConnectionList {
    scope: Scope,
    selected: Option<String>,
    scroll: ScrollHandle,
}

impl Scope {
    fn includes(self, entry: &Entry) -> bool {
        match self {
            Scope::All => true,
            Scope::Favorites => entry.state.favorite,
            Scope::Online => entry.session.is_some_and(|ws| ws.active.is_some()),
        }
    }
}

impl ConnectionList {
    fn reset_cursor(&mut self) {
        self.selected = None;
        self.scroll.set_offset(Default::default());
    }
    fn step(&mut self, entries: &[Entry], up: bool) {
        if entries.is_empty() {
            self.reset_cursor();
            return;
        }
        let current = entries
            .iter()
            .position(|e| self.selected.as_ref() == Some(&e.config.id));
        let last = entries.len() - 1;
        let index = match (current, up) {
            (None | Some(0), true) => last,
            (Some(i), true) => i - 1,
            (Some(i), false) if i < last => i + 1,
            _ => 0,
        };
        self.selected = Some(entries[index].config.id.clone());
        self.scroll.scroll_to_item(index);
    }
}

fn connection_matches(p: &Profile, query: &str) -> bool {
    query.is_empty()
        || [&p.name, &p.address]
            .iter()
            .any(|s| s.to_lowercase().contains(query))
        || (p.mode == Mode::Sentinel && p.service.to_lowercase().contains(query))
}

fn database_label(current: u32, default_db: u32, compact: bool) -> String {
    if current == default_db || compact {
        format!("DB {current}")
    } else {
        tf!(
            "当前 DB {current}   ·   默认 DB {default_db}",
            "DB {current}   ·   Default DB {default_db}"
        )
    }
}

struct Entry<'a> {
    config: &'a Profile,
    session: Option<&'a Workspace>,
    temporary: bool,
    state: ProfileState,
}
impl Entry<'_> {
    fn target(&self) -> &Profile {
        self.session
            .and_then(|ws| ws.target.as_ref())
            .unwrap_or(self.config)
    }
    fn status(&self) -> (u32, &'static str) {
        match self.session {
            Some(ws) if ws.active.is_some() => (GREEN, tr("已连接")),
            Some(ws) if ws.connecting => (AMBER, tr("连接中")),
            Some(_) => (RED, tr("连接失败")),
            None => (MUTED, tr("未连接")),
        }
    }
    fn sort_key(&self) -> (u8, bool, std::cmp::Reverse<i64>) {
        let group = match self.session {
            Some(ws) if ws.active.is_some() => 0,
            Some(_) => 1,
            None => 2,
        };
        (
            group,
            !self.state.favorite,
            std::cmp::Reverse(self.state.opened),
        )
    }
}

// Merge configured and temporary connections by profile ID, never by
// endpoint. Two profiles can intentionally share a host, port and DB.
fn catalog<'a>(
    profiles: &'a [Profile],
    states: &HashMap<String, ProfileState>,
    sessions: impl Iterator<Item = &'a Workspace>,
    query: &str,
) -> Vec<Entry<'a>> {
    let mut sessions = sessions
        .filter_map(|ws| Some((ws.target.as_ref()?.id.as_str(), ws)))
        .collect::<HashMap<_, _>>();
    let mut entries = Vec::new();
    for config in profiles {
        let session = sessions.remove(config.id.as_str());
        if connection_matches(config, query)
            || session
                .and_then(|ws| ws.target.as_ref())
                .is_some_and(|p| connection_matches(p, query))
        {
            entries.push(Entry {
                config,
                session,
                temporary: false,
                state: states.get(&config.id).copied().unwrap_or_default(),
            });
        }
    }
    for ws in sessions.into_values() {
        if let Some(config) = &ws.target
            && connection_matches(config, query)
        {
            entries.push(Entry {
                config,
                session: Some(ws),
                temporary: true,
                state: ProfileState::default(),
            });
        }
    }
    entries.sort_by(|a, b| {
        a.sort_key()
            .cmp(&b.sort_key())
            .then_with(|| a.config.id.cmp(&b.config.id))
    });
    entries
}

fn new_connection(s: &mut Desk, w: &mut Window, c: &mut Cx) {
    s.show_settings(
        Profile {
            name: tr("新连接").into(),
            ..Profile::local()
        },
        w,
        c,
    )
}

fn card_action(
    id: String,
    icon: &str,
    title: &'static str,
    color: u32,
    cx: &mut Cx,
    action: impl Fn(&mut Desk, &mut Window, &mut Cx) + 'static,
) -> Stateful<Div> {
    clickable(id, cx, action)
        .size(px(29.))
        .justify_center()
        .rounded_md()
        .hover(|r| r.bg(palette::rgb(HOVER)))
        .when(matches!(icon, "pencil" | "trash"), |r| {
            r.invisible().group_hover("profile-row", |r| r.visible())
        })
        .child(glyph(icon, 15., color))
        .tooltip(move |w, c| Tooltip::new(title).build(w, c))
}

impl Desk {
    fn connection_entries(&self, cx: &App) -> Vec<Entry<'_>> {
        let query = val(&self.connection_filter, cx).trim().to_lowercase();
        catalog(&self.profiles, &self.states, self.sessions(), &query)
    }
    pub(crate) fn reset_connection_search(&mut self, w: &mut Window, c: &mut Cx) {
        self.connections = Default::default();
        set(&self.connection_filter, "", w, c);
    }
    pub(crate) fn step_connection(&mut self, up: bool, w: &mut Window, c: &mut Cx) -> bool {
        if !self.connection_filter.focus_handle(c).is_focused(w)
            || self
                .connection_filter
                .update(c, |f, c| f.marked_text_range(w, c).is_some())
        {
            return false;
        }
        let mut list = std::mem::take(&mut self.connections);
        let mut entries = self.connection_entries(c);
        entries.retain(|e| list.scope.includes(e));
        if self.connection_menu
            && list.selected.is_none()
            && val(&self.connection_filter, c).is_empty()
        {
            list.selected = self.active.as_ref().map(|p| p.id.clone());
        }
        list.step(&entries, up);
        self.connections = list;
        true
    }
    pub(crate) fn clear_unmatched_filter(&self, w: &mut Window, c: &mut Cx) {
        if !val(&self.connection_filter, c).is_empty() && self.connection_entries(c).is_empty() {
            set(&self.connection_filter, "", w, c);
        }
    }
    pub(crate) fn request_remove(&mut self, id: &str, w: &mut Window, c: &mut Cx) {
        if self.catalog_pending.is_some() {
            self.fail(tr("正在更新连接配置，请稍候"));
            return;
        }
        if let Some(saved) = self.profiles.iter().find(|p| p.id == id) {
            self.confirm = Some(Confirm::Remove(saved.clone()));
            w.focus(&self.focus, c);
        }
    }
    pub(crate) fn connection_search(w: &mut Window, cx: &mut Cx) -> Field {
        let field = input("", tr("搜索连接名或地址"), false, w, cx);
        cx.subscribe_in(&field, w, |s, _, e: &InputEvent, w, c| {
            if s.confirm.is_some() || (!s.connection_menu && s.tab != Tab::Home) {
                return;
            }
            match e {
                InputEvent::Change => {
                    s.connections.reset_cursor();
                    c.notify();
                }
                InputEvent::PressEnter { .. } => {
                    let mut entries = s.connection_entries(c);
                    entries.retain(|e| s.connections.scope.includes(e));
                    let chosen = match &s.connections.selected {
                        Some(id) => entries.iter().find(|e| &e.config.id == id),
                        None if entries.len() == 1 => entries.first(),
                        _ => None,
                    };
                    if let Some(entry) = chosen {
                        s.enter_connection(entry.config.clone(), w, c);
                        c.notify();
                    }
                }
                _ => {}
            }
        })
        .detach();
        field
    }
    fn enter_connection(&mut self, p: Profile, w: &mut Window, c: &mut Cx) {
        self.connection_menu = false;
        w.focus(&self.focus, c);
        if let Some(id) = self.session_id(&p.id) {
            self.activate_workspace(id, w, c);
        } else {
            // A password-free server can be opened directly. If the server
            // requires credentials, a failed connect keeps the form accessible.
            self.intent(Intent::Connect(Box::new(p), None), w, c);
        }
    }
    pub(crate) fn open_switcher(&mut self, w: &mut Window, c: &mut Cx) {
        if !self.can_move() {
            return;
        }
        self.connections = Default::default();
        self.connection_menu = true;
        self.completion = None;
        self.tools.show_searches = false;
        set(&self.connection_filter, "", w, c);
        self.connection_filter.update(c, |f, c| f.focus(w, c));
    }
    fn connection_input(&self) -> impl IntoElement {
        Input::new(&self.connection_filter)
            .h(px(33.))
            .text_size(px(12.))
            .cleanable(true)
            .prefix(glyph("search", 14., MUTED))
            .when(self.tab == Tab::Home, |i| {
                i.suffix(
                    muted(if cfg!(target_os = "macos") {
                        "⌘K"
                    } else {
                        "Ctrl K"
                    })
                    .text_size(px(11.)),
                )
            })
    }
    fn entry_button(&self, entry: &Entry, compact: bool, cx: &mut Cx) -> Stateful<Div> {
        let p = entry.target();
        let selected = self.connections.selected.as_ref() == Some(&entry.config.id);
        let ws = entry.session;
        let active = ws.and_then(|s| s.active.as_ref());
        let db = active.unwrap_or(p).db;
        let current = ws.is_some_and(|s| s.uid == self.uid);
        let dirty = ws.is_some_and(|s| {
            (if current {
                s.db_dirty(db, self.uid, cx)
            } else {
                s.database.has_drafts()
            }) || s.other_dbs.values().any(DatabaseView::has_drafts)
        });
        let (color, status) = entry.status();
        let (icon, tint) = match p.mode {
            Mode::Single => ("server", BLUE),
            Mode::Cluster => ("network", 0xc3a6ff),
            Mode::Sentinel => ("radio-tower", GREEN),
        };
        let tint = if p.production { RED } else { tint };
        let stale =
            !desk_storage::same_target(p, entry.config) || p.production != entry.config.production;
        let mut detail = tf!(
            "{} · {} · {}\n{}\n默认 DB {}",
            "{} · {} · {}\n{}\nDefault DB {}",
            p.name,
            status,
            p.mode.label(),
            p.address,
            entry.config.db
        );
        if active.is_some() {
            detail.push_str(&tf!(" · 当前 DB {db}", " · Current DB {db}"));
        }
        if let Some(dt) = chrono::DateTime::from_timestamp_millis(entry.state.opened)
            .filter(|_| entry.state.opened > 0)
        {
            detail.push_str(&tf!(
                "\n最近连接  {}",
                "\nLast opened  {}",
                dt.with_timezone(&chrono::Local).format("%m-%d %H:%M")
            ));
        }
        if stale {
            detail.push_str(&tf!(
                "\n断开后重新打开将使用 {} · DB {}",
                "\nReconnect to {} · DB {}",
                entry.config.address,
                entry.config.db
            ));
        }
        if dirty {
            detail.push_str(tr("\n有未保存的草稿"));
        }
        let mut summary = p.address.split(',').next().unwrap_or_default().to_string();
        if !compact {
            if p.mode == Mode::Sentinel && !p.service.trim().is_empty() {
                summary.push_str(&format!("   ·   {}", p.service));
            }
            if p.ssh {
                summary.push_str("   ·   SSH");
            }
            if p.tls {
                summary.push_str("   ·   TLS");
            }
            if entry.temporary {
                summary.push_str(tr("   ·   临时"));
            }
        }
        let profile = entry.config.clone();
        clickable(format!("enter-{}", p.id), cx, move |s, w, c| {
            s.enter_connection(profile.clone(), w, c)
        })
        .flex_1()
        .flex_shrink(1.)
        .min_w_0()
        .h_full()
        .pl(px(10.))
        .pr(px(10.))
        .gap(px(if compact { 9. } else { 14. }))
        .rounded(px(8.))
        .when(compact, |r| {
            r.hover(|r| r.bg(palette::rgb(CTRL))).when(
                selected
                    || (current
                        && self.connections.selected.is_none()
                        && val(&self.connection_filter, cx).is_empty()),
                |r| r.bg(palette::rgb(SELECT)),
            )
        })
        .when(!compact, |r| {
            r.child(
                row()
                    .size(px(36.))
                    .flex_shrink_0()
                    .justify_center()
                    .rounded(px(10.))
                    .bg(rgba((tint << 8) | 0x1c))
                    .child(glyph(icon, 21., tint)),
            )
        })
        .when(compact, |r| r.child(dot(color)))
        .child(
            col()
                .flex_1()
                .gap(px(if compact { 3. } else { 6. }))
                .child(
                    row()
                        .gap_2()
                        .child(
                            label(preview(&p.name, 80))
                                .text_size(px(if compact { 13. } else { 14. }))
                                .truncate(),
                        )
                        .when(p.production, |r| r.child(badge(tr("生产"), RED)))
                        .when(stale, |r| r.child(badge(tr("待重连"), AMBER)))
                        .when(dirty, |r| {
                            if compact {
                                r.child(dot(AMBER))
                            } else {
                                r.child(badge(tr("有草稿"), AMBER))
                            }
                        }),
                )
                .child(
                    row()
                        .gap_2()
                        .child(
                            muted(summary)
                                .text_size(px(if compact { 11. } else { 12. }))
                                .truncate(),
                        )
                        .child(
                            muted(format!(
                                "·   {}",
                                database_label(db, entry.config.db, compact)
                            ))
                            .flex_shrink_0()
                            .text_size(px(if compact {
                                11.
                            } else {
                                12.
                            })),
                        ),
                ),
        )
        .when(!compact, |r| {
            r.child(muted(p.mode.label()).w(px(116.)).flex_shrink_0())
                .child(
                    row()
                        .w(px(105.))
                        .flex_shrink_0()
                        .gap(px(7.))
                        .child(dot(color))
                        .child(muted(status).text_color(palette::rgb(color))),
                )
        })
        .when(compact && current, |r| r.child(glyph("check", 15., BLUE)))
        .tooltip(move |w, c| Tooltip::new(detail.clone()).build(w, c))
    }
    fn home_card(&self, entry: &Entry, cx: &mut Cx) -> Div {
        let p = entry.config;
        let id = p.id.clone();
        let favorite = entry.state.favorite;
        let edit = p.clone();
        let selected = self.connections.selected.as_ref() == Some(&p.id);
        let mut card = row()
            .group("profile-row")
            .h(px(70.))
            .w_full()
            .flex_shrink_0()
            .rounded(px(9.))
            .when(selected, |r| r.bg(palette::rgb(SELECT)))
            .when(!selected, |r| r.hover(|r| r.bg(palette::rgb(CTRL))))
            .pr_2()
            .gap_1()
            .child(self.entry_button(entry, false, cx));
        let slot = || div().w(px(29.)).flex_shrink_0();
        if let Some(ws) = entry.session {
            let uid = ws.uid;
            let online = ws.active.is_some();
            card = card.child(card_action(
                format!("disconnect-{uid}"),
                if online { "power" } else { "x" },
                if online {
                    tr("断开连接")
                } else {
                    tr("关闭此连接")
                },
                MUTED,
                cx,
                move |s, w, c| s.disconnect_from_home(uid, false, w, c),
            ));
        } else {
            card = card.child(slot());
        }
        if !entry.temporary {
            card = card.child(card_action(
                format!("star-{id}"),
                if favorite { "star-fill" } else { "star" },
                if favorite {
                    tr("取消收藏")
                } else {
                    tr("收藏连接")
                },
                if favorite { AMBER } else { MUTED },
                cx,
                move |s, _, _| s.favorite_profile(&id),
            ));
        } else {
            card = card.child(slot());
        }
        card = card.child(card_action(
            format!("edit-{}", p.id),
            "pencil",
            tr("编辑连接"),
            MUTED,
            cx,
            move |s, w, c| {
                s.show_settings(edit.clone(), w, c);
                if edit.remember {
                    s.send(Req::Edit(edit.clone()));
                }
            },
        ));
        if !entry.temporary {
            let id = p.id.clone();
            card = card.child(card_action(
                format!("remove-{id}"),
                "trash",
                tr("删除配置"),
                MUTED,
                cx,
                move |s, w, c| s.request_remove(&id, w, c),
            ));
        } else {
            card = card.child(slot());
        }
        card
    }
    pub(super) fn home_empty(&self) -> bool {
        self.profiles.is_empty() && self.sessions().next().is_none()
    }

    pub(super) fn create_connection_button(&self, cx: &mut Cx) -> Stateful<Div> {
        btn("add-profile", "", true, cx, new_connection)
            .h(px(33.))
            .px(px(14.))
            .child(glyph("plus", 15., 0xffffff))
            .child(tr("新建连接"))
    }

    pub(super) fn connections_home(&self, cx: &mut Cx) -> Div {
        let mut entries = self.connection_entries(cx);
        if self.home_empty() {
            static LOGO: LazyLock<Arc<Image>> = LazyLock::new(|| {
                Arc::new(Image::from_bytes(
                    ImageFormat::Png,
                    include_bytes!("../../../../assets/redis-desk.png").to_vec(),
                ))
            });
            return col()
                .size_full()
                .items_center()
                .justify_center()
                .gap_3()
                .child(img(Arc::clone(&LOGO)).size(px(84.)))
                .child(heading(tr("添加第一个 Redis 连接")).mt_2())
                .child(muted(tr("支持单实例、Sentinel 和 Cluster")))
                .child(self.create_connection_button(cx).mt_3());
        }
        let mut filters = row().gap(px(22.));
        for (scope, id, title) in [
            (Scope::All, "scope-all", tr("全部")),
            (Scope::Favorites, "scope-starred", tr("收藏")),
            (Scope::Online, "scope-online", tr("已连接")),
        ] {
            let count = entries.iter().filter(|entry| scope.includes(entry)).count();
            let on = self.connections.scope == scope;
            filters = filters.child(
                clickable(id, cx, move |s, w, c| {
                    s.connections.scope = scope;
                    s.connections.reset_cursor();
                    s.connection_filter.update(c, |f, c| f.focus(w, c));
                    c.notify();
                })
                .h(px(47.))
                .gap_2()
                .px_1()
                .border_b_2()
                .border_color(if on { palette::rgb(BRAND) } else { rgba(0) })
                .text_color(palette::rgb(if on { FG } else { MUTED }))
                .when(on, |r| r.font_weight(FontWeight::SEMIBOLD))
                .hover(|r| r.text_color(palette::rgb(FG)))
                .child(title)
                .child(muted(count.to_string()).text_size(px(11.))),
            );
        }
        entries.retain(|e| self.connections.scope.includes(e));
        let heading = row()
            .flex_shrink_0()
            .mb_4()
            .child(heading(tf!("连接", "Connections")).text_size(px(25.)))
            .child(spacer())
            .child(self.create_connection_button(cx));
        let toolbar = row()
            .flex_shrink_0()
            .mb_2()
            .border_b_1()
            .border_color(palette::rgb(EDGE))
            .child(filters)
            .child(spacer())
            .child(div().w(px(272.)).mb_1().child(self.connection_input()));
        let mut list = col()
            .flex_1()
            .w_full()
            .id("home-list")
            .track_scroll(&self.connections.scroll)
            .overflow_y_scroll()
            .pb_5();
        for entry in &entries {
            list = list.child(self.home_card(entry, cx));
        }
        if entries.is_empty() {
            list = list.child(
                col()
                    .items_center()
                    .mt_8()
                    .gap_3()
                    .child(muted(tr("没有匹配的连接")))
                    .child(btn(
                        "clear-connection-search",
                        tr("清除筛选"),
                        false,
                        cx,
                        |s, w, c| s.reset_connection_search(w, c),
                    )),
            );
        }
        col().size_full().items_center().child(
            col()
                .size_full()
                .max_w(px(944.))
                .px(px(44.))
                .pt(px(48.))
                .child(heading)
                .child(toolbar)
                .child(list),
        )
    }
    pub(super) fn connecting_view(&self, cx: &mut Cx) -> Div {
        let name = self.target.as_ref().map_or("", |p| p.name.as_str());
        col()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .child(glyph("loader-circle", 24., BLUE))
            .child(heading(tf!(
                "正在连接 {}",
                "Connecting to {}",
                preview(name, 35)
            )))
            .child(btn(
                "cancel-connection",
                tr("取消连接"),
                false,
                cx,
                |s, w, c| s.intent(Intent::Disconnect, w, c),
            ))
    }
    pub(super) fn connection_picker(&self, cx: &mut Cx) -> Div {
        let entries = self.connection_entries(cx);
        let mut list = col()
            .max_h(px(312.))
            .id("quick-connections")
            .track_scroll(&self.connections.scroll)
            .overflow_y_scroll()
            .gap(px(2.));
        for entry in &entries {
            list = list.child(
                row()
                    .h(px(54.))
                    .flex_shrink_0()
                    .child(self.entry_button(entry, true, cx)),
            );
        }
        if entries.is_empty() {
            list = list.child(muted(tr("没有匹配的连接")).p_3());
        }
        let menu = col()
            .absolute()
            .top(px(super::navigation::BAR_HEIGHT))
            .left(self.nav_anchors.connection.offset())
            .w(px(354.))
            .p(px(7.))
            .gap(px(6.))
            .bg(palette::rgb(PANEL))
            .rounded(px(10.))
            .border_1()
            .border_color(palette::rgb(LINE))
            .shadow_xl()
            .on_mouse_down(MouseButton::Left, |_, _, c| c.stop_propagation())
            .on_mouse_down(MouseButton::Right, |_, _, c| c.stop_propagation())
            .child(div().p_1().child(self.connection_input()))
            .child(list)
            .child(div().h(px(1.)).bg(palette::rgb(EDGE)))
            .child(
                clickable("manage-connections", cx, |s, w, c| s.go_home(w, c))
                    .h(px(34.))
                    .gap_2()
                    .rounded_md()
                    .px_2()
                    .hover(|r| r.bg(palette::rgb(CTRL)))
                    .child(glyph("house", 15., MUTED))
                    .child(tr("管理连接"))
                    .child(spacer())
                    .child(glyph("arrow-right", 14., MUTED)),
            )
            .child(
                clickable("disconnect-current", cx, |s, w, c| {
                    s.dismiss_switcher(w, c);
                    s.intent(Intent::Disconnect, w, c);
                })
                .h(px(34.))
                .gap_2()
                .rounded_md()
                .px_2()
                .hover(|r| r.bg(palette::rgb(HOVER)))
                .text_color(palette::rgb(RED))
                .child(glyph("power", 15., RED))
                .child(tr("断开当前连接")),
            );
        div()
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, c| s.dismiss_switcher(w, c)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|s, _, w, c| s.dismiss_switcher(w, c)),
            )
            .child(menu)
    }
    pub(crate) fn dismiss_switcher(&mut self, w: &mut Window, c: &mut Cx) {
        self.connection_menu = false;
        w.focus(&self.focus, c);
        c.stop_propagation();
        c.notify();
    }
}
#[cfg(test)]
mod tests {
    use super::{
        HashMap, Mode, Profile, ProfileState, catalog, connection_matches, database_label,
    };
    #[test]
    fn first_launch_and_saved_connections_do_not_require_live_sessions() {
        let mut states = HashMap::new();
        assert!(catalog(&[], &states, std::iter::empty(), "").is_empty());
        let profiles = ["local", "recent", "favorite"].map(|id| Profile {
            id: id.into(),
            name: id.into(),
            ..Profile::local()
        });
        states.insert(
            "recent".into(),
            ProfileState {
                favorite: false,
                opened: 20,
            },
        );
        states.insert(
            "favorite".into(),
            ProfileState {
                favorite: true,
                opened: 10,
            },
        );
        let entries = catalog(&profiles, &states, std::iter::empty(), "");
        assert_eq!(
            entries
                .iter()
                .map(|e| e.config.id.as_str())
                .collect::<Vec<_>>(),
            ["favorite", "recent", "local"]
        );
        assert!(
            entries
                .iter()
                .all(|e| e.status().1 == "未连接" && !e.temporary)
        );
        assert_eq!(
            catalog(&profiles, &states, std::iter::empty(), "recent").len(),
            1
        );
        assert!(catalog(&profiles, &states, std::iter::empty(), "absent").is_empty());
    }
    #[test]
    fn cursor_wraps_and_follows_identity_across_reordering() {
        let profiles = ["a", "b", "c"].map(|id| Profile {
            id: id.into(),
            ..Profile::local()
        });
        let mut entries = catalog(&profiles, &HashMap::new(), std::iter::empty(), "");
        let mut list = super::ConnectionList::default();
        list.step(&entries, true);
        assert_eq!(list.selected.as_deref(), Some("c"));
        list.step(&entries, false);
        assert_eq!(list.selected.as_deref(), Some("a"));
        entries.swap(0, 1);
        list.step(&entries, false);
        assert_eq!(list.selected.as_deref(), Some("c"));
        list.step(&[], false);
        assert!(list.selected.is_none());
    }
    #[test]
    fn scopes_keep_favorites_separate_from_online_sessions() {
        let profiles = [Profile::local()];
        let states = HashMap::from([(
            profiles[0].id.clone(),
            ProfileState {
                favorite: true,
                opened: 0,
            },
        )]);
        let entries = catalog(&profiles, &states, std::iter::empty(), "");
        assert!(super::Scope::All.includes(&entries[0]));
        assert!(super::Scope::Favorites.includes(&entries[0]));
        assert!(!super::Scope::Online.includes(&entries[0]));
    }
    #[test]
    fn filter_connection_names_addresses_and_sentinel_services() {
        let p = Profile {
            name: "上海 Cache".into(),
            address: "Redis.Local:6399".into(),
            mode: Mode::Sentinel,
            service: "Primary".into(),
            ..Profile::local()
        };
        for q in ["cache", "上海", "local", "6399", "primary", ""] {
            assert!(connection_matches(&p, q));
        }
        assert!(!connection_matches(&p, "6398"));
        // The form can retain a hidden service name after a mode change.
        assert!(!connection_matches(
            &Profile {
                mode: Mode::Single,
                ..p
            },
            "primary"
        ));
    }
    #[test]
    fn card_distinguishes_the_current_db_from_the_saved_default() {
        assert_eq!(database_label(0, 3, false), "当前 DB 0   ·   默认 DB 3");
        assert_eq!(database_label(3, 3, false), "DB 3");
        assert_eq!(database_label(0, 3, true), "DB 0");
    }
}
