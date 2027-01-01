use super::*;
use desk_core::i18n::tr;
use desk_core::tf;
use gpui_kit::component::{TitleBar, tooltip::Tooltip};
use std::sync::{Arc, LazyLock};
mod connections;
pub(crate) use connections::ConnectionList;
mod data_tools;
mod database_picker;
mod inspector;
mod journal_view;
mod key_workspace;
mod learning_view;
mod library_panel;
mod members;
mod messages_view;
mod stream_view;
pub(crate) use inspector::{DiffView as Inspector, Viewer};
mod navigation;
pub(crate) use navigation::{NavAnchors, TopMenu, display_key};
mod lookup;
mod operations_view;
mod panels;
pub(super) use lookup::QuickOpen;
mod tools;
mod transfer;
mod updates;
pub(super) use members::PageHistory;
pub(super) use panels::PanelWidths;
pub(crate) use transfer::DestinationForm;

pub const BG: u32 = 0x1c1e24;
pub const PANEL: u32 = 0x202229;
pub(super) const SIDE: u32 = 0x16181e;
pub(super) const CODE: u32 = 0x1b1d23;
pub(super) const CTRL: u32 = 0x2a2e37;
pub(super) const HOVER: u32 = 0x30343e;
pub const EDGE: u32 = 0x323641;
pub const LINE: u32 = 0x393f4d;
pub const MUTED: u32 = 0xa1abbe;
pub const FG: u32 = 0xedeff5;
pub const BLUE: u32 = 0x91b8ff;
pub const GREEN: u32 = 0x60d6ac;
pub const RED: u32 = 0xff8585;
pub const AMBER: u32 = 0xf5b875;
pub const SELECT: u32 = 0x243451;
pub(super) const PRIMARY: u32 = 0xcd4035;
pub(super) const BRAND: u32 = 0xff8277;
pub(super) const PICK: u32 = 0x492c2d;
pub(super) const RAIL_FG: u32 = 0xc4cad6;
pub(super) const RAIL_HOVER: u32 = 0x25262b;
pub(super) const RAIL_SELECTED: u32 = 0x2a2b30;
pub(super) const RAIL_ACCENT: u32 = 0xff897b;
pub(super) const MONO: &str = if cfg!(target_os = "macos") {
    "Menlo"
} else if cfg!(windows) {
    "Consolas"
} else {
    "monospace"
};

pub fn apply_theme(cx: &mut App) {
    let t = Theme::global_mut(cx);
    t.font_size = px(13.);
    t.mono_font_family = MONO.into();
    t.mono_font_size = px(13.);
    t.radius = px(6.);
    t.colors.background = palette::rgb(BG).into();
    t.colors.foreground = palette::rgb(FG).into();
    t.colors.border = palette::rgb(EDGE).into();
    t.colors.input = palette::rgb(0x303541).into();
    t.colors.ring = palette::rgb(0x598af4).into();
    t.colors.caret = palette::rgb(BLUE).into();
    t.colors.muted_foreground = palette::rgb(MUTED).into();
    t.colors.selection = rgba(0x4c82e358).into();
    let editor = &mut std::sync::Arc::make_mut(&mut t.highlight_theme).style;
    editor.editor_background = Some(palette::rgb(CODE).into());
    editor.editor_gutter_background = Some(palette::rgb(CODE).into());
    editor.editor_foreground = Some(palette::rgb(FG).into());
    editor.editor_line_number = Some(palette::rgb(0x69758b).into());
    editor.editor_active_line_number = Some(palette::rgb(BLUE).into());
    editor.editor_active_line = Some(palette::rgb(0x1c212d).into());
}

pub fn row() -> Div {
    div().flex().flex_row().items_center().min_w_0()
}
pub fn col() -> Div {
    div().flex().flex_col().min_h_0().min_w_0()
}
pub fn muted(t: impl Into<String>) -> Div {
    div()
        .text_size(px(12.))
        .text_color(palette::rgb(MUTED))
        .child(t.into())
}
pub fn heading(t: impl Into<String>) -> Div {
    div()
        .text_size(px(19.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(t.into())
}
pub fn label(t: impl Into<String>) -> Div {
    div()
        .text_size(px(13.))
        .font_weight(FontWeight::SEMIBOLD)
        .child(t.into())
}
pub fn spacer() -> Div {
    div().flex_1()
}
pub fn divider() -> Div {
    div()
        .h(px(15.))
        .w(px(1.))
        .bg(palette::rgb(LINE))
        .flex_shrink_0()
}

#[cfg(target_os = "linux")]
pub(super) const APP_ICON: &[u8] = include_bytes!("../../../assets/redis-desk.png");

fn brand_mark(scale: f32) -> impl IntoElement {
    // Use native pixels at 100% to 200% display scaling, in quarter steps.
    static MARKS: LazyLock<[Arc<Image>; 5]> = LazyLock::new(|| {
        [
            include_bytes!("../../../assets/rd-mark.png").as_slice(),
            include_bytes!("../../../assets/rd-mark@1.25x.png").as_slice(),
            include_bytes!("../../../assets/rd-mark@1.5x.png").as_slice(),
            include_bytes!("../../../assets/rd-mark@1.75x.png").as_slice(),
            include_bytes!("../../../assets/rd-mark@2x.png").as_slice(),
        ]
        .map(|bytes| Arc::new(Image::from_bytes(ImageFormat::Png, bytes.to_vec())))
    });
    let index = ((scale - 1.).clamp(0., 1.) * 4.).round() as usize;
    img(Arc::clone(&MARKS[index]))
        .w(px(32.))
        .h(px(20.))
        .flex_shrink_0()
        .with_fallback(|| label(APP_NAME).into_any_element())
}

pub fn glyph(name: &str, size: f32, color: u32) -> impl IntoElement {
    svg()
        .path(format!("icons/{name}.svg"))
        .size(px(size))
        .text_color(palette::rgb(color))
        .flex_shrink_0()
}
fn dot(color: u32) -> Div {
    div()
        .size(px(7.))
        .rounded_full()
        .bg(palette::rgb(color))
        .flex_shrink_0()
}
pub fn mono(t: impl Into<String>) -> Div {
    div().font_family(MONO).child(t.into())
}
pub fn preview(s: &str, n: usize) -> String {
    let mut iter = s.chars();
    let mut x = iter
        .by_ref()
        .take(n)
        .collect::<String>()
        .replace(['\r', '\n'], " ");
    if iter.next().is_some() {
        x.push('…');
    }
    x
}
pub fn badge(title: impl Into<String>, color: u32) -> Div {
    row()
        .h(px(19.))
        .px(px(6.))
        .rounded(px(4.))
        .flex_shrink_0()
        .text_size(px(10.))
        .font_weight(FontWeight::SEMIBOLD)
        .bg(rgba((color << 8) | 0x1d))
        .text_color(palette::rgb(color))
        .child(title.into())
}
pub fn type_style(kind: &str) -> (&'static str, u32) {
    match kind {
        "string" => ("STRING", GREEN),
        "hash" => ("HASH", 0xc3a6ff),
        "list" => ("LIST", BLUE),
        "zset" => ("ZSET", 0xc3a6ff),
        "set" => ("SET", AMBER),
        "stream" => ("STREAM", 0xfa97bd),
        "json" => ("JSON", 0xbfd981),
        _ => ("KEY", MUTED),
    }
}
fn kind_mark(kind: &str) -> Div {
    let (name, color) = type_style(kind);
    let initial = match kind {
        "set" => "{}",
        "stream" => "X",
        _ => &name[..1],
    };
    badge(initial, color)
        .font_family(MONO)
        .w(px(21.))
        .px_0()
        .justify_center()
        .text_size(px(11.))
}
fn type_badge(kind: &str) -> Div {
    let (title, color) = type_style(kind);
    badge(title, color).w(px(52.)).justify_center().px_0()
}
pub fn clickable(
    id: impl Into<String>,
    cx: &mut Cx,
    f: impl Fn(&mut Desk, &mut Window, &mut Cx) + 'static,
) -> Stateful<Div> {
    row()
        .id(SharedString::from(id.into()))
        .cursor_pointer()
        .flex_shrink_0()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(cx.listener(move |this, _, w, cx| {
            f(this, w, cx);
            cx.notify()
        }))
}
enum ButtonStyle {
    Default,
    Primary,
    Danger,
}
pub fn btn(
    id: impl Into<String>,
    title: impl Into<String>,
    active: bool,
    cx: &mut Cx,
    f: impl Fn(&mut Desk, &mut Window, &mut Cx) + 'static,
) -> Stateful<Div> {
    let style = if active {
        ButtonStyle::Primary
    } else {
        ButtonStyle::Default
    };
    button(id, title, style, cx, f)
}
fn button(
    id: impl Into<String>,
    title: impl Into<String>,
    style: ButtonStyle,
    cx: &mut Cx,
    f: impl Fn(&mut Desk, &mut Window, &mut Cx) + 'static,
) -> Stateful<Div> {
    let title = title.into();
    let (fill, edge, hover, text) = match style {
        ButtonStyle::Default => (CTRL, LINE, 0x343b49, FG),
        ButtonStyle::Primary => (PRIMARY, PRIMARY, 0xb9372f, 0xffffff),
        ButtonStyle::Danger => (0xbc414a, 0xe4656a, 0xcd5058, 0xffffff),
    };
    clickable(id, cx, f)
        .justify_center()
        .gap(px(6.))
        .px(px(12.))
        .h(px(30.))
        .rounded(px(6.))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .border_1()
        .border_color(palette::rgb(edge))
        .bg(palette::rgb(fill))
        .text_color(palette::rgb(text))
        .hover(move |s| s.bg(palette::rgb(hover)))
        .active(|s| s.opacity(0.76))
        .when(!title.is_empty(), |r| r.child(title))
}
pub fn tool(
    id: &'static str,
    name: &'static str,
    tip: &'static str,
    color: u32,
    cx: &mut Cx,
    f: impl Fn(&mut Desk, &mut Window, &mut Cx) + 'static,
) -> Stateful<Div> {
    clickable(id, cx, f)
        .size(px(28.))
        .justify_center()
        .rounded(px(6.))
        .hover(|r| r.bg(palette::rgb(HOVER)))
        .active(|r| r.bg(palette::rgb(SELECT)))
        .child(glyph(name, 15., color))
        .tooltip(move |w, cx| Tooltip::new(tip).build(w, cx))
}
pub fn segment(
    id: &'static str,
    title: &'static str,
    on: bool,
    cx: &mut Cx,
    f: impl Fn(&mut Desk, &mut Window, &mut Cx) + 'static,
) -> Stateful<Div> {
    clickable(id, cx, f)
        .h(px(25.))
        .px(px(10.))
        .justify_center()
        .rounded(px(5.))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette::rgb(if on { FG } else { MUTED }))
        .when(on, |r| r.bg(palette::rgb(0x343b49)).shadow_sm())
        .when(!on, |r| r.hover(|r| r.text_color(palette::rgb(FG))))
        .child(title)
}
fn value_tab(
    id: &'static str,
    title: &'static str,
    on: bool,
    cx: &mut Cx,
    action: impl Fn(&mut Desk, &mut Window, &mut Cx) + 'static,
) -> Stateful<Div> {
    clickable(id, cx, action)
        .h_full()
        .px_1()
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(palette::rgb(if on { FG } else { MUTED }))
        .border_b_2()
        .border_color(if on { palette::rgb(BRAND) } else { rgba(0) })
        .hover(|v| v.text_color(palette::rgb(BRAND)))
        .child(title)
}
pub fn segments() -> Div {
    row()
        .p(px(3.))
        .gap(px(2.))
        .rounded(px(8.))
        .bg(palette::rgb(CODE))
        .border_1()
        .border_color(palette::rgb(EDGE))
}

impl Desk {
    fn popup_button(
        &self,
        kind: PopupKind,
        id: &'static str,
        tip: &'static str,
        cx: &mut Cx,
    ) -> Div {
        let anchor = std::rc::Rc::new(std::cell::Cell::new(Point::default()));
        let position = anchor.clone();
        let open = self.popup.as_ref().is_some_and(|menu| menu.kind == kind);
        let button = clickable(id, cx, move |s, w, c| {
            let target = if kind == PopupKind::Browser {
                Vec::new()
            } else if let Some(key) = &s.page.key {
                key.clone()
            } else {
                return;
            };
            s.open_popup(target, kind, position.get(), w, c);
        })
        .size(px(28.))
        .justify_center()
        .rounded_md()
        .hover(|r| r.bg(palette::rgb(HOVER)))
        .when(open, |r| r.bg(palette::rgb(SELECT)))
        .when(!open, |r| {
            r.tooltip(move |w, c| Tooltip::new(tip).build(w, c))
        })
        .child(glyph("ellipsis", 15., if open { BRAND } else { MUTED }));
        row()
            .flex_shrink_0()
            .on_children_prepainted(move |bounds, _, _| {
                if let Some(b) = bounds.first() {
                    anchor.set(point(b.right(), b.bottom() + px(4.)))
                }
            })
            .child(button)
    }
    fn value_more(&self, cx: &mut Cx) -> Div {
        self.popup_button(
            PopupKind::Preview,
            "editor-options",
            tr("更多 · 预览格式与数据对比"),
            cx,
        )
    }
    fn detail(&self, cx: &mut Cx) -> Div {
        let mut pane = col()
            .size_full()
            .px(px(20.))
            .pt(px(12.))
            .pb(px(10.))
            .gap(px(if self.dock.is_some() { 6. } else { 9. }));
        if self.reads.document.is_some() && self.reads.observing.is_none() {
            return pane
                .justify_center()
                .items_center()
                .child(muted(tr("正在读取数据…")));
        }
        if let Some(form) = &self.page.new_key {
            return form.view(self, cx);
        }
        let doc = self.page.doc.as_ref();
        let ty = if let Some(d) = doc {
            d.kind.as_str()
        } else {
            if self.page.key.is_some() {
                return pane
                    .justify_center()
                    .items_center()
                    .child(heading(tr("无法读取此 Key")))
                    .child(muted(tr("请检查 Key 是否仍存在，或重试读取。")))
                    .child(btn("retry", tr("重新读取"), true, cx, |s, w, c| {
                        s.intent(Intent::Switch(s.page.id), w, c)
                    }));
            }
            return pane
                .justify_center()
                .items_center()
                .gap_2()
                .child(glyph("database-search", 22., MUTED))
                .child(muted(tr("选择要查看的 Key")))
                .child(
                    clickable("empty-quick", cx, Desk::open_quick)
                        .child(muted(lookup::quick_open_hint()).text_size(px(11.)))
                        .hover(|r| r.bg(palette::rgb(HOVER))),
                );
        };
        if let Some(d) = doc {
            let name = display_key(&d.key);
            let copy_name = std::str::from_utf8(&d.key)
                .ok()
                .filter(|s| !s.is_empty() && !s.chars().any(char::is_control));
            pane = pane
                .child(
                    row()
                        .h(px(28.))
                        .gap_1()
                        .flex_shrink_0()
                        .child(type_badge(ty))
                        .child(
                            mono(name)
                                .truncate()
                                .text_size(px(if self.widths.compact(cx) { 15. } else { 17. }))
                                .font_weight(FontWeight::SEMIBOLD)
                                .mr_1(),
                        )
                        .when_some(copy_name, |r, name| {
                            let name = name.to_owned();
                            r.child(tool(
                                "copy-key",
                                "copy",
                                tr("复制 Key"),
                                MUTED,
                                cx,
                                move |s, _, c| {
                                    c.write_to_clipboard(ClipboardItem::new_string(name.clone()));
                                    s.note(tr("已复制 Key"));
                                },
                            ))
                        })
                        .child(spacer())
                        .child(self.favorite_button("star-key", Item::Key(d.key.clone()), cx))
                        .when(self.page.appending.is_some(), |r| {
                            r.child(tool(
                                "reveal-key",
                                "folder-open",
                                tr("在键浏览器中定位"),
                                MUTED,
                                cx,
                                Desk::reveal_key,
                            ))
                        })
                        .when(self.page.appending.is_none(), |bar| {
                            bar.child(tool(
                                "reload-doc",
                                "refresh-cw",
                                tr("刷新当前页"),
                                MUTED,
                                cx,
                                |s, w, c| s.intent(Intent::Refresh, w, c),
                            ))
                            .child(self.refresh_picker(cx))
                            .child(self.popup_button(
                                PopupKind::Document,
                                "document-menu",
                                tr("Key 操作"),
                                cx,
                            ))
                        }),
                )
                .child(
                    row()
                        .gap(px(11.))
                        .flex_shrink_0()
                        .when(self.page.watch.highlighted(), |r| {
                            r.child(badge(tr("已变化"), GREEN))
                        })
                        .child(self.ttl_chip(d.key.clone(), cx))
                        .when(
                            !d.truncated
                                && ty == "string"
                                && d.rows.first().is_some_and(|r| !r.binary),
                            |r| {
                                let original = d.rows[0].text.len();
                                let draft = self.page.with_text(cx, str::len);
                                let size = if draft == original || self.widths.compact(cx) {
                                    format!("{draft} B")
                                } else {
                                    format!("{original} → {draft} B")
                                };
                                r.child(divider()).child(muted(size).flex_shrink_0())
                            },
                        )
                        .child(spacer())
                        .when_some(d.total, |r, total| {
                            r.child(muted(tf!("共 {total} 项", "{total} items")))
                        })
                        .when_some(self.page.added.as_ref(), |r, added| {
                            r.child(badge(
                                tf!("已添加 {} 项", "Added {} items", added.count),
                                GREEN,
                            ))
                        })
                        .when(self.locked, |r| r.child(badge(tr("只读"), AMBER))),
                );
            if let Some(grid) = &self.page.grid {
                return pane.child(grid.view(self, cx));
            }
            if let Some(form) = &self.page.appending {
                return pane.child(self.append_view(d, form, cx));
            }
            if let Some(preview) = &self.page.preview {
                return pane.child(preview.render(cx));
            }
            if matches!(ty, "hash" | "set" | "zset" | "list" | "stream") {
                pane = pane.child(self.member_search(d, cx));
            }
            if ty == "json" {
                let pending_path = self.page.pending_json_path(cx);
                pane = pane.child(
                    row()
                        .gap_2()
                        .child(div().flex_1().child(Input::new(&self.page.filter)))
                        .when(pending_path, |r| {
                            let loaded = d.filter.clone();
                            r.child(muted(tr("路径待查询")).text_color(palette::rgb(AMBER)))
                                .child(btn(
                                    "restore-json-path",
                                    tr("还原"),
                                    false,
                                    cx,
                                    move |s, w, c| {
                                        set(&s.page.filter, loaded.clone(), w, c);
                                    },
                                ))
                        })
                        .child(btn(
                            "filter",
                            if ty == "json" {
                                tr("查询路径")
                            } else {
                                tr("筛选")
                            },
                            false,
                            cx,
                            |s, w, c| s.intent(Intent::Reload, w, c),
                        )),
                );
            }
            if ty == "json"
                && let Some(r) = d.rows.first()
                && !r.binary
                && let Ok(json) = serde_json::from_str::<serde_json::Value>(&r.text)
            {
                let paths = json_nodes(&json, &d.filter);
                if !paths.is_empty() {
                    let mut tree = col()
                        .id("json-tree")
                        .overflow_y_scroll()
                        .h(px(124.))
                        .gap_1();
                    for (i, (path, depth, label)) in paths.into_iter().enumerate() {
                        let k = d.key.clone();
                        tree = tree.child(
                            btn(format!("path{i}"), "", false, cx, move |s, w, c| {
                                s.intent(
                                    Intent::Open(k.clone(), 0, path.clone(), MemberMode::Browse),
                                    w,
                                    c,
                                )
                            })
                            .justify_start()
                            .pl(px(9. + depth as f32 * 14.))
                            .h(px(25.))
                            .child(mono(label).truncate().text_color(palette::rgb(BLUE))),
                        );
                    }
                    pane = pane.child(tree);
                }
            }
            if !matches!(ty, "string" | "json") {
                pane = pane
                    .child(self.member_controls(d, cx))
                    .child(self.members(d, false, cx));
                if ty == "stream" {
                    pane = pane
                        .child(
                            row()
                                .gap_2()
                                .child(
                                    muted(if d.groups.is_empty() {
                                        tr("暂无消费组").into()
                                    } else {
                                        tf!("消费组  {}", "Groups  {}", d.groups.join("  / "))
                                    })
                                    .flex_1()
                                    .truncate(),
                                )
                                .child(
                                    btn("stream-manager", tr("消费管理"), false, cx, {
                                        let key = d.key.clone();
                                        move |s, w, c| s.open_stream(key.clone(), w, c)
                                    })
                                    .child(glyph(
                                        "users-round",
                                        14.,
                                        BLUE,
                                    )),
                                ),
                        )
                        .child(
                            row()
                                .gap_2()
                                .child(muted(tr("组名")))
                                .child(div().flex_1().child(Input::new(&self.page.field)))
                                .child(btn("group+", tr("创建组"), false, cx, |s, _, c| {
                                    s.submit(Edit::GroupAdd, c)
                                }))
                                .child(btn("group-", tr("删除组"), false, cx, |s, _, c| {
                                    s.submit(Edit::GroupDelete, c)
                                })),
                        );
                }
            }
        }
        if ty == "zset" && doc.is_some_and(|d| !d.rows.is_empty()) {
            pane = pane.child(
                row()
                    .gap_2()
                    .child(muted(tr("成员")))
                    .child(div().flex_1().child(Input::new(&self.page.field))),
            );
        }
        let binary = doc.is_some_and(|d| {
            d.truncated || d.rows.get(self.page.selected).is_some_and(|r| r.binary)
        });
        let can_write =
            !binary && !matches!(ty, "set" | "stream") && doc.is_some_and(|d| !d.rows.is_empty());
        let inline = self.page.inline.is_some();
        let valid_json = matches!(self.page.hint, inspect::Hint::Json);
        let invalid_json =
            self.page.checks_json() && matches!(self.page.hint, inspect::Hint::Invalid(_));
        let has_value = doc.is_some_and(|d| d.rows.get(self.page.selected).is_some());
        let table_only = self.page.table_only(cx);
        if has_value && ty != "set" && !inline && !table_only {
            let supports_json = !binary && matches!(ty, "string" | "json" | "hash" | "list");
            let mut tools = row()
                .h(px(36.))
                .gap_1()
                .flex_shrink_0()
                .border_b_1()
                .border_color(palette::rgb(EDGE));
            if supports_json && (valid_json || self.page.presentation.is_some()) {
                tools = tools.child(
                    row()
                        .h_full()
                        .gap_2()
                        .child(value_tab(
                            "raw",
                            tr("原文"),
                            self.page.presentation.is_none(),
                            cx,
                            |s, w, c| {
                                if s.page.presentation.is_some() {
                                    s.write(s.page.text(c), w, c);
                                }
                            },
                        ))
                        .child(value_tab(
                            "json-mode",
                            "JSON",
                            self.page.presentation.is_some(),
                            cx,
                            |s, w, c| {
                                if s.page.presentation.is_none() {
                                    match json::Presentation::new(s.page.text(c)) {
                                        Ok(view) => s.show_json(view, w, c),
                                        Err(e) => s.fail(tf!(
                                            "无法解析 JSON · {e}",
                                            "Cannot parse JSON · {e}"
                                        )),
                                    }
                                }
                            },
                        )),
                );
            } else {
                tools = tools.child(muted(if binary {
                    tr("只读预览")
                } else {
                    match ty {
                        "zset" => tr("分数"),
                        "stream" => tr("消息内容"),
                        _ => tr("原文"),
                    }
                }));
            }
            {
                let action = match &self.page.hint {
                    inspect::Hint::Decode(label) => Some((
                        *label,
                        tr("只读预览，保留原始数据").to_string(),
                        inspect::Mode::Auto,
                    )),
                    inspect::Hint::Time(text) => {
                        Some((tr("时间戳"), text.clone(), inspect::Mode::Time))
                    }
                    inspect::Hint::Json => Some((
                        tr("结构"),
                        tr("搜索或折叠 JSON 节点").to_string(),
                        inspect::Mode::Json,
                    )),
                    _ => None,
                };
                if let Some((title, tip, mode)) = action {
                    tools = tools.child(
                        clickable("quick-preview", cx, move |s, w, c| {
                            s.preview_value(mode, w, c)
                        })
                        .h(px(26.))
                        .gap_1()
                        .px_2()
                        .rounded_md()
                        .text_size(px(12.))
                        .text_color(palette::rgb(BLUE))
                        .hover(|r| r.bg(palette::rgb(SELECT)))
                        .child(glyph(
                            if valid_json {
                                "list-tree"
                            } else if mode == inspect::Mode::Time {
                                "clock"
                            } else {
                                "scan-eye"
                            },
                            14.,
                            BLUE,
                        ))
                        .child(title)
                        .tooltip(move |w, c| Tooltip::new(tip.clone()).build(w, c)),
                    );
                }
            }
            tools = tools.child(spacer());
            if self.page.can_find() {
                tools = tools.child(tool(
                    "find-value",
                    "search",
                    tr("查找替换 · ⌘/Ctrl F"),
                    MUTED,
                    cx,
                    |s, w, c| s.open_find(w, c),
                ));
            }
            if valid_json && supports_json {
                tools = tools.child(
                    tool(
                        "format",
                        "braces",
                        tr("将 JSON 格式化写入草稿"),
                        MUTED,
                        cx,
                        |s, w, c| match json::Presentation::new(s.page.text(c)) {
                            Ok(view) => {
                                s.show_json(view.apply_format(), w, c);
                                s.note(tr("草稿已格式化，保存后生效"))
                            }
                            Err(e) => s.fail(tf!("无法格式化 · {e}", "Cannot format · {e}")),
                        },
                    )
                    .when(!self.widths.compact(cx), |r| {
                        r.w(px(70.)).gap_1().child(muted(tr("格式化")))
                    }),
                );
            }
            tools = tools.child(
                tool(
                    "copy-value",
                    "copy",
                    tr("复制当前内容"),
                    MUTED,
                    cx,
                    |s, _, c| {
                        let text = s.page.editor.read(c).value().to_string();
                        c.write_to_clipboard(ClipboardItem::new_string(text));
                        s.note(tr("已复制当前内容"))
                    },
                )
                .when(!self.widths.compact(cx), |r| {
                    r.w(px(58.)).gap_1().child(muted(tr("复制")))
                }),
            );
            if !doc.is_some_and(|d| d.truncated) {
                tools = tools.child(self.value_more(cx));
            }
            pane = self.find_actions(pane, cx);
            pane = pane.child(if let Some(bar) = &self.page.find {
                self.find_bar(bar, cx)
            } else {
                tools
            });
            let area = col()
                .flex_1()
                .min_h(px(62.))
                .overflow_hidden()
                .when(
                    invalid_json
                        || self.page.conflict.is_some()
                        || self.page.watch.changed_row(self.page.selected),
                    |r| r.border_l_2(),
                )
                .border_color(palette::rgb(if invalid_json {
                    RED
                } else if self.page.conflict.is_some() {
                    AMBER
                } else if self.page.watch.changed_row(self.page.selected) {
                    GREEN
                } else {
                    EDGE
                }))
                .bg(palette::rgb(CODE))
                .py(px(4.));
            pane = pane.child(
                area.child(
                    Editor::new(&self.page.editor)
                        .appearance(false)
                        .bordered(false)
                        .readonly(!can_write || self.pending.is_some() || self.locked)
                        .h(relative(1.))
                        .text_size(px(13.))
                        .line_height(px(23.)),
                ),
            );
            if let inspect::Hint::Invalid(problem) = &self.page.hint {
                let message = problem.clone();
                pane = pane.child(
                    muted(message.clone())
                        .text_color(palette::rgb(if invalid_json { RED } else { AMBER }))
                        .truncate()
                        .id("json-error")
                        .tooltip(move |w, c| Tooltip::new(message.clone()).build(w, c)),
                );
            }
        }
        if self.page.conflict.is_some() {
            pane = pane.child(
                row()
                    .gap_2()
                    .flex_shrink_0()
                    .p_2()
                    .rounded_md()
                    .bg(palette::rgb(PANEL))
                    .child(glyph("triangle-alert", 14., AMBER))
                    .child(
                        muted(tr("服务端已变化，草稿未写入"))
                            .truncate()
                            .flex_1()
                            .text_color(palette::rgb(AMBER)),
                    )
                    .child(btn(
                        "resolve",
                        tr("保留草稿，更新基准"),
                        false,
                        cx,
                        |s, _, _| {
                            if let Some(latest) = s.page.conflict.take() {
                                let selected = s.page.selected;
                                if let Some(row) =
                                    s.page.doc.as_mut().and_then(|d| d.rows.get_mut(selected))
                                {
                                    row.text.clone_from(&latest);
                                }
                                s.page.original = latest;
                                s.note(tr("请核对草稿后再次保存"))
                            }
                        },
                    )),
            );
        }
        let dirty = self.page.dirty(cx);
        let compact = self.widths.compact(cx);
        if inline {
            pane = pane.child(
                row()
                    .gap_2()
                    .child(muted(tr("Enter 保存 · Esc 取消")))
                    .child(spacer())
                    .child(btn(
                        "inline-expand",
                        tr("展开编辑"),
                        false,
                        cx,
                        |s, w, c| s.expand_hash(w, c),
                    )),
            );
        }
        pane.child(
            row()
                .flex_shrink_0()
                .gap_2()
                .border_t_1()
                .border_color(palette::rgb(EDGE))
                .pt_2()
                .min_h(px(37.))
                .when(ty != "set", |r| {
                    r.child(
                        row()
                            .gap_2()
                            .child(dot(if dirty { AMBER } else { 0x738099 }))
                            .when(!(dirty && compact), |r| {
                                r.child(
                                    muted(if dirty {
                                        tr("未保存")
                                    } else if self.locked || binary || !can_write {
                                        tr("只读预览")
                                    } else {
                                        tr("已保存")
                                    })
                                    .text_size(px(11.)),
                                )
                            }),
                    )
                })
                .when(
                    !binary
                        && doc.is_some_and(|d| !d.rows.is_empty())
                        && matches!(ty, "hash" | "set" | "zset"),
                    |r| {
                        r.child(
                            btn("remove", tr("删除选中项"), false, cx, |s, _, c| {
                                s.submit(Edit::Remove, c)
                            })
                            .text_color(palette::rgb(RED)),
                        )
                    },
                )
                .child(spacer())
                .when(!dirty && has_value && can_write && !self.locked, |r| {
                    r.child(muted(if valid_json {
                        tr("JSON 有效")
                    } else {
                        "UTF-8"
                    }))
                })
                .when(has_value && (ty == "set" || (table_only && !inline)), |r| {
                    r.child(self.value_more(cx))
                })
                .when(dirty && has_value && can_write, |r| {
                    r.child(
                        clickable("revert-value", cx, |s, w, c| {
                            s.intent(Intent::RevertValue, w, c)
                        })
                        .h(px(30.))
                        .px_2()
                        .gap_1()
                        .rounded_md()
                        .hover(|v| v.bg(palette::rgb(HOVER)))
                        .child(glyph("undo-2", 14., MUTED))
                        .when(!compact, |b| b.child(muted(tr("还原"))))
                        .tooltip(|w, c| Tooltip::new(tr("还原本地原值，不写入 Redis")).build(w, c)),
                    )
                })
                .when(dirty && has_value, |r| {
                    r.child(
                        btn(
                            "compare-draft",
                            if self.page.conflict.is_some() {
                                tr("查看冲突")
                            } else {
                                tr("查看修改")
                            },
                            false,
                            cx,
                            |s, w, c| s.compare_value(w, c),
                        )
                        .px_2(),
                    )
                })
                .when(
                    dirty && can_write && !invalid_json && !self.page.pending_json_path(cx),
                    |r| {
                        r.child(
                            btn("submit", tr("保存修改"), true, cx, move |s, _, c| {
                                s.submit(Edit::Update, c)
                            })
                            .h(px(33.))
                            .px(px(16.))
                            .tooltip(|w, c| {
                                Tooltip::new(tr("保存修改 · Cmd / Ctrl + S")).build(w, c)
                            }),
                        )
                    },
                ),
        )
    }

    fn confirm_view(&self, cx: &mut Cx) -> Div {
        let target = match &self.confirm {
            Some(Confirm::Remove(profile)) => Some(profile),
            Some(Confirm::DisconnectSession(uid)) => self
                .parked
                .get(uid)
                .and_then(|ws| ws.active.as_ref().or(ws.target.as_ref())),
            Some(Confirm::Client(_)) => None,
            _ => self.active.as_ref().or(self.target.as_ref()),
        };
        let (action, icon, color, danger) = match &self.confirm {
            Some(Confirm::Save(m)) if matches!(m.action, Edit::PatchHash(_)) => {
                (tr("保存表格"), "shield-check", BLUE, false)
            }
            Some(Confirm::Save(m)) if m.action.is_create() => {
                (tr("确认创建"), "database-plus", BLUE, false)
            }
            Some(Confirm::Publish(_)) => (tr("确认发布"), "send", BLUE, false),
            Some(Confirm::Settle(m)) if matches!(m.action, desk_redis_client::Settlement::Ack) => {
                (tr("确认消息"), "check-check", AMBER, false)
            }
            Some(Confirm::Settle(_)) => (tr("重新分配"), "arrow-right-left", AMBER, false),
            Some(Confirm::Client(_)) => (tr("断开客户端"), "unplug", RED, true),
            Some(Confirm::DisconnectSession(_)) => (tr("断开连接"), "power", RED, true),
            Some(Confirm::Remove(_)) => (tr("删除配置"), "trash", RED, true),
            Some(Confirm::ClearReceipts) => (tr("清空操作记录"), "trash", RED, true),
            Some(Confirm::Restore(_)) => (tr("确认恢复"), "rotate-ccw", AMBER, true),
            Some(Confirm::ClearHistory) => (tr("清空历史"), "rotate-ccw-clock", AMBER, true),
            Some(Confirm::Unlock) => (tr("临时解锁"), "lock-open", AMBER, false),
            Some(Confirm::Console(_)) => (tr("执行命令"), "triangle-alert", AMBER, true),
            Some(Confirm::Discard(_)) => (tr("放弃草稿"), "triangle-alert", AMBER, true),
            _ => (tr("确认删除"), "trash", RED, true),
        };
        let title = match &self.confirm {
            Some(Confirm::Client(_)) => {
                tr("断开后，正在处理的请求可能受影响。客户端仍可重新连接。").into()
            }
            Some(Confirm::ClearReceipts)=>tr("清空当前连接、当前 DB 的操作记录和对应恢复快照？清空后无法再用这些快照恢复。Redis 数据不会改变。").into(),
            Some(Confirm::Restore(_))=>tr("恢复前将再次核对内容和绝对过期时间。如已变化，操作会取消。").into(),
            Some(Confirm::ClearHistory) => {
                tr("清空当前 DB 的浏览、搜索、查询历史和本次会话命令记录？收藏和已打开的标签页将保留。")
                    .into()
            }
            Some(Confirm::Unlock) => {
                tr("临时解锁生产环境？返回首页、切换 DB、切换连接或重连后将恢复只读。").into()
            }
            Some(Confirm::Remove(p)) => {
                let mut message =
                    tr("将删除本机保存的配置、凭据、收藏和历史。Redis 中的数据不受影响。").to_string();
                if self.session_id(&p.id).is_some() {
                    message.push_str(tr("当前会话会转为临时连接，标签页和草稿保留到断开时。"));
                }
                message
            }
            Some(Confirm::DisconnectSession(uid)) => tf!("断开将关闭此连接所有 DB 的标签页，并放弃 {} 份未保存的草稿。", "Disconnecting closes all DB tabs on this connection and discards {} unsaved drafts.",
                self.parked.get(uid).map_or(0, |ws| ws.draft_count(cx))
            ),
            Some(Confirm::Publish(p)) => tf!("向频道「{}」发布 {} 字节？订阅者会立即收到消息，所有 DB 共用频道。", "Publish to “{}” ({} bytes)? Subscribers receive it immediately. Channels span all DBs.",
                preview(&p.channel, 90),
                p.body.len()
            ),
            Some(Confirm::Settle(m)) => match &m.action {
                desk_redis_client::Settlement::Ack => tf!("确认这 {} 条消息？它们将从该组的待确认列表移除，Stream 中的原消息保留。", "Acknowledge {} entries? They leave the pending list but remain in the stream.",
                    m.entries.len()
                ),
                desk_redis_client::Settlement::Claim {
                    target,
                    min_idle_ms,
                } => tf!("将 {} 条消息分配给「{}」？最小空闲时间为 {} 秒。若原消费者仍在处理，可能发生重复消费。", "Reassign {} entries to “{}” after at least {} idle seconds? An active consumer may process them twice.",
                    m.entries.len(),
                    preview(target, 70),
                    min_idle_ms / 1000
                ),
            },
            Some(Confirm::Console(plan)) => plan.warning(),
            Some(Confirm::Discard(op)) => match **op {
                Intent::Connect(..) | Intent::Disconnect => tf!("重新连接或断开将关闭此连接所有 DB 的标签页，并放弃 {} 份未保存的草稿。", "Reconnecting or disconnecting closes all DB tabs on this connection and discards {} drafts.",
                    self.draft_count(cx)
                ),
                Intent::RevertValue => tf!("放弃「{}」当前值的修改并还原到本地原值？不会写入 Redis。","Discard edits to the current value of “{}” and revert to the local original? Redis will not be modified.", self.page.title(cx)),
                Intent::Close(id) => tf!("关闭「{}」并放弃未保存的草稿？", "Close “{}” and discard the unsaved draft?",
                    self.find_page(id).map(|p| p.title(cx)).unwrap_or_default()
                ),
                _ => tr("放弃当前未保存的草稿？").into(),
            },
            Some(Confirm::Save(m)) => {
                let name = navigation::display_key(&m.key);
                match m.action {
                    Edit::PatchHash(ref rows) => {
                        let added = rows.iter().filter(|r| r.original.is_none()).count();
                        tf!("保存「{name}」的 {} 项修改和 {added} 个新增字段？会核对全部原值，任一冲突时整批取消。", "Save changes to “{name}” ({} edits and {added} new fields)? Any conflict cancels the batch.",
                            rows.len() - added
                        )
                    }
                    Edit::Create | Edit::CreateRows(_) => tf!("创建 {name} · {}{} · {}？", "Create {name} · {}{} · {}?",
                        m.kind,
                        match &m.action {
                            Edit::CreateRows(rows) => tf!(" · {} 项", " · {} items", rows.len()),
                            _ => String::new(),
                        },
                        m.ttl
                            .map(|s| tf!("TTL {s} 秒", "TTL {s} s"))
                            .unwrap_or(tr("永久").into())
                    ),
                    Edit::Delete
                        if self
                            .all_pages()
                            .any(|p| p.key.as_deref() == Some(&m.key) && p.dirty(cx)) =>
                    {
                        tf!("删除整个 Key「{name}」并放弃此标签的草稿？请先确认已有备份，部分 Key 无法恢复。", "Delete “{name}” and discard this draft? Check your backup first. Some keys cannot be restored.")
                    }
                    Edit::Delete => tf!("删除整个 Key「{name}」？请先确认已有备份，部分 Key 无法恢复。", "Delete the entire key “{name}”? Check your backup first. Some keys cannot be restored."),
                    Edit::GroupDelete => tf!("删除「{name}」的消费组「{}」？该组的待确认消息记录将丢失。", "Delete group “{0}” from “{name}”? Its pending entry records will be lost.",
                        m.field
                    ),
                    Edit::Remove => {
                        let mut message = tf!("从「{name}」删除「{}」？如果这是最后一项，Redis 会同时移除该 Key。", "Remove “{0}” from “{name}”? Redis deletes the key if this is the last item.",
                            m.field
                        );
                        if self.page.dirty(cx) {
                            message.push_str(tr("此项未保存的草稿也会丢弃。"));
                        }
                        message
                    }
                    _ => tf!("从 {name} 删除「{}」？", "Remove “{0}” from {name}?", m.field),
                }
            }
            _ => String::new(),
        };
        col()
            .absolute()
            .inset_0()
            .justify_center()
            .items_center()
            .bg(rgba(0x060a12b0))
            .occlude()
            .child(
                col()
                    .w(px(460.))
                    .bg(palette::rgb(PANEL))
                    .rounded_xl()
                    .shadow_xl()
                    .border_1()
                    .border_color(palette::rgb(EDGE))
                    .gap_4()
                    .p_5()
                    .child(
                        row()
                            .gap_2()
                            .child(glyph(icon, 19., color))
                            .child(heading(action)),
                    )
                    .when_some(target, |r, p| {
                        r.child(muted(format!(
                            "{}   /   {}   /   DB {}",
                            p.name, p.address, p.db
                        )))
                    })
                    .when_some(
                        self.confirm.as_ref().and_then(|v| match v {
                            Confirm::Client(peer) => Some(peer),
                            _ => None,
                        }),
                        |r, peer| {
                            r.child(
                                col()
                                    .gap_2()
                                    .p_3()
                                    .bg(palette::rgb(CODE))
                                    .rounded_md()
                                    .child(
                                        label(format!("#{}  {}", peer.id, preview(&peer.name, 40)))
                                            .truncate(),
                                    )
                                    .child(
                                        mono(format!(
                                            "{}  ·  DB {}",
                                            peer.addr,
                                            peer.db.unwrap_or_default()
                                        ))
                                        .truncate(),
                                    )
                                    .child(
                                        muted(tf!(
                                            "节点 {}  ·  用户 {}",
                                            "Node {}  ·  User {}",
                                            peer.node,
                                            if peer.user.is_empty() {
                                                tr("未知")
                                            } else {
                                                &peer.user
                                            }
                                        ))
                                        .truncate(),
                                    ),
                            )
                        },
                    )
                    .when_some(self.restore_review(), |el, details| el.child(details))
                    .when_some(self.message_review(), |el, details| el.child(details))
                    .child(div().child(preview(&title, 220)))
                    .child(
                        row()
                            .justify_end()
                            .gap_2()
                            .child(btn(
                                "no",
                                if matches!(self.confirm, Some(Confirm::Discard(_))) {
                                    tr("继续编辑")
                                } else {
                                    tr("取消")
                                },
                                false,
                                cx,
                                |s, _, _| s.confirm = None,
                            ))
                            .child(button(
                                "yes",
                                action,
                                if danger {
                                    ButtonStyle::Danger
                                } else {
                                    ButtonStyle::Primary
                                },
                                cx,
                                |s, w, c| s.confirm(w, c),
                            )),
                    ),
            )
    }
}
impl Render for Desk {
    fn render(&mut self, window: &mut Window, cx: &mut Cx) -> impl IntoElement {
        let root = col()
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(palette::rgb(BG))
            .text_color(palette::rgb(FG))
            .text_size(px(13.))
            .track_focus(&self.focus)
            .on_action(cx.listener(|s, _: &Quit, w, c| {
                if s.can_exit(w, c) {
                    c.quit();
                }
            }))
            .capture_key_down(cx.listener(|s, event, w, c| s.key_shortcut(event, w, c)));
        let root =
            if self.learn.visible() {
                root.child(self.learning_view(window, cx))
            } else if self.tab == Tab::Settings && !self.connecting {
                root.child(self.home_bar(window, cx))
                    .child(col().flex_1().child(self.settings_view(cx)))
            } else if self.tab == Tab::Home && self.active.is_none() && !self.connecting {
                root.child(self.home_bar(window, cx))
                    .child(col().flex_1().child(self.connections_home(cx)))
                    .when(
                        self.err
                            || self.storage_error.is_some()
                            || self.catalog_pending.is_some()
                            || self.busy > 0,
                        |r| r.child(self.footer(cx)),
                    )
            } else {
                root.child(self.bar(cx)).child(
                    row()
                        .flex_1()
                        .min_h_0()
                        .items_stretch()
                        .child(self.rail(cx))
                        .child(
                            col()
                                .flex_1()
                                .min_w_0()
                                .child(self.panels(
                                    window.viewport_size().width - px(navigation::RAIL),
                                    cx,
                                ))
                                .child(self.footer(cx)),
                        ),
                )
            };
        let root = root.when_some(self.top_menu, |r, m| r.child(self.top_picker(m, cx)));
        if self.updates.visible {
            return root.child(self.update_dialog(window, cx));
        }
        if self.learn.visible() {
            return root;
        }
        root.when(self.refresh_menu, |r| r.child(self.refresh_options(cx)))
            .when_some(self.quick.as_ref(), |r, q| r.child(self.quick_view(q, cx)))
            .when(self.connection_menu && self.active.is_some(), |r| {
                r.child(self.connection_picker(cx))
            })
            .when_some(self.db_picker.as_ref(), |r, p| {
                r.child(self.database_menu(p, cx))
            })
            .when_some(self.inspector.as_ref(), |r, v| {
                r.child(self.inspector_view(v, cx))
            })
            .when_some(self.popup.as_ref(), |r, p| {
                r.child(self.menu_view(p, window, cx))
            })
            .when_some(self.dialog.as_ref(), |r, d| {
                r.child(self.key_dialog_view(d, cx))
            })
            .when(self.confirm.is_some(), |d| d.child(self.confirm_view(cx)))
            .when_some(self.tools.sheet.as_ref(), |r, sheet| {
                r.child(self.data_sheet(sheet, cx))
            })
    }
}

// Limit both tree generation and depth, independently of how large the document is.
fn json_nodes(v: &serde_json::Value, base: &str) -> Vec<(String, usize, String)> {
    use serde_json::Value;
    fn visit(v: &Value, p: &str, d: usize, out: &mut Vec<(String, usize, String)>) {
        if d >= 8 || out.len() >= 120 {
            return;
        }
        let mut child = |s: String, x: &Value| {
            if out.len() >= 120 {
                return false;
            }
            let path = format!("{p}{s}");
            let label = match x {
                Value::Array(a) => format!("▾  {s}   [ {} ]", a.len()),
                Value::Object(o) => format!("▾  {s}   {{ {} }}", o.len()),
                x => format!("{s}   {}", preview(&x.to_string(), 45)),
            };
            out.push((path.clone(), d, label));
            visit(x, &path, d + 1, out);
            true
        };
        match v {
            Value::Object(map) => {
                for (k, x) in map {
                    if !k.is_empty()
                        && k.chars().all(|c| c.is_alphanumeric() || c == '_')
                        && !child(format!(".{k}"), x)
                    {
                        break;
                    }
                }
            }
            Value::Array(a) => {
                for (i, x) in a.iter().enumerate() {
                    if !child(format!("[{i}]"), x) {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    if base.starts_with('$') {
        return vec![];
    }
    let mut out = vec![];
    if !base.is_empty() && base != "." {
        out.push((".".to_owned(), 0, tr("↑  根节点").into()))
    }
    visit(v, if base == "." { "" } else { base }, 0, &mut out);
    out
}
