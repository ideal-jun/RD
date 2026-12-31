use super::navigation::display_key;
use super::*;
use crate::key_ops::{MenuAction, TimeMode};
use crate::key_tree::Layout;
use desk_core::i18n::tr;
use desk_core::tf;

fn browser_actions(
    layout: Layout,
    descending: bool,
    selecting: bool,
) -> Vec<(MenuAction, &'static str, &'static str)> {
    use MenuAction::*;
    let mut values = Vec::with_capacity(8);
    values.push((
        TreeView,
        if layout == Layout::Tree {
            "check"
        } else {
            "folder"
        },
        tr("目录"),
    ));
    values.push((
        FlatView,
        if layout == Layout::Flat {
            "check"
        } else {
            "list"
        },
        tr("平铺"),
    ));
    values.push((
        QuickOpen,
        super::lookup::QUICK_OPEN_ICON,
        super::lookup::quick_open_hint(),
    ));
    if !selecting {
        values.push((StartSelection, "list-checks", tr("批量选择")));
    }
    values.push((ImportKeys, "file-up", tr("导入")));
    values.push(if descending {
        (ReverseSort, "arrow-down-a-z", tr("名称升序"))
    } else {
        (ReverseSort, "arrow-down-z-a", tr("名称降序"))
    });
    if layout == Layout::Tree {
        values.push((ExpandAll, "unfold-vertical", tr("全部展开")));
        values.push((CollapseAll, "fold-vertical", tr("全部折叠")));
    }
    values
}

// Keep the distinguishing suffix of namespaced keys in narrow tabs.
fn tab_caption(title: &str) -> String {
    if title.chars().nth(18).is_none() {
        return title.to_owned();
    }
    let start = title.char_indices().rev().nth(10).unwrap().0;
    format!(
        "{}…{}",
        title.chars().take(6).collect::<String>(),
        &title[start..]
    )
}

impl Page {
    pub(crate) fn title(&self, cx: &App) -> String {
        if let Some(draft) = &self.new_key {
            let name = draft.name(cx);
            return if name.is_empty() {
                tf!("新建 Key {}", "New key {}", self.id)
            } else {
                preview(&name, 180)
            };
        }
        match self.key.as_deref() {
            None => tr("未命名").into(),
            Some([]) => tr("(空 Key)").into(),
            Some(bytes) => display_key(bytes),
        }
    }
}
impl Desk {
    fn tab_item(&self, p: &Page, cx: &mut Cx) -> Stateful<Div> {
        let id = p.id;
        let active = id == self.page.id;
        let title = p.title(cx);
        let dirty = if active {
            p.dirty(cx)
        } else {
            p.background_dirty
        };

        let key = p.key.clone();
        let caption = match key.as_deref().and_then(|k| std::str::from_utf8(k).ok()) {
            Some(text) if text.len() > title.len() && !text.chars().any(char::is_control) => {
                tab_caption(text)
            }
            _ => tab_caption(&title),
        };
        let tip = if dirty {
            format!("{} · {}", title, tr("未保存"))
        } else {
            title
        };
        row()
            .id(("key-tab", id))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |s, _, w, c| {
                    c.stop_propagation();
                    s.intent(Intent::Close(id), w, c);
                }),
            )
            .h_full()
            .flex_shrink_0()
            .pr_1()
            .border_r_1()
            .border_color(palette::rgb(EDGE))
            .when(active, |r| {
                r.bg(palette::rgb(BG)).relative().child(
                    div()
                        .absolute()
                        .top_0()
                        .h(px(2.))
                        .w_full()
                        .bg(palette::rgb(BRAND)),
                )
            })
            .when(!active, |r| r.hover(|s| s.bg(palette::rgb(CTRL))))
            .when_some(key, |r, key| {
                r.on_mouse_down(
                    MouseButton::Right,
                    cx.listener(move |s, e: &MouseDownEvent, w, c| {
                        s.open_popup(key.clone(), PopupKind::Key, e.position, w, c);
                    }),
                )
            })
            .child(
                clickable(format!("activate-{id}"), cx, move |s, w, c| {
                    s.intent(Intent::Switch(id), w, c)
                })
                .h_full()
                .max_w(px(208.))
                .pl_3()
                .pr_1()
                .gap(px(7.))
                .when(p.new_key.is_some(), |r| {
                    r.child(glyph("file-plus", 14., BRAND))
                })
                .when(p.new_key.is_none(), |r| {
                    r.child(kind_mark(p.doc.as_ref().map_or("", |d| d.kind.as_str())))
                })
                .child(
                    div()
                        .font_family(MONO)
                        .truncate()
                        .text_size(px(12.))
                        .text_color(palette::rgb(if active { FG } else { 0xb6bfd1 }))
                        .child(caption),
                )
                .child(dot(AMBER).flex_shrink_0().when(!dirty, |r| r.invisible()))
                .tooltip(move |w, c| Tooltip::new(tip.clone()).build(w, c)),
            )
            .child(
                clickable(format!("close-{id}"), cx, move |s, w, c| {
                    c.stop_propagation();
                    s.intent(Intent::Close(id), w, c)
                })
                .size(px(20.))
                .justify_center()
                .rounded(px(4.))
                .hover(|s| s.bg(palette::rgb(LINE)))
                .child(glyph("x", 13., MUTED))
                .tooltip(|w, c| Tooltip::new(tr("关闭标签 · 也可用鼠标中键")).build(w, c)),
            )
    }
    pub(super) fn data_workspace(&self, cx: &mut Cx) -> Div {
        if self.page.id == 0 {
            return self.detail(cx);
        }
        let strip = row()
            .id("key-tabs")
            .h_full()
            .overflow_x_scroll()
            .flex_1()
            .track_scroll(&self.tab_scroll)
            .children(self.all_pages().map(|p| self.tab_item(p, cx)));
        let bar = row()
            .flex_shrink_0()
            .h(px(40.))
            .bg(palette::rgb(SIDE))
            .border_b_1()
            .border_color(palette::rgb(EDGE))
            .pr_1()
            .child(strip)
            .when(!self.background.is_empty(), |r| {
                r.child(tool(
                    "tab-left",
                    "chevron-left",
                    tr("上一个标签"),
                    MUTED,
                    cx,
                    |s, w, c| s.cycle(true, w, c),
                ))
                .child(tool(
                    "tab-right",
                    "chevron-right",
                    tr("下一个标签"),
                    MUTED,
                    cx,
                    |s, w, c| s.cycle(false, w, c),
                ))
            })
            .child(tool(
                "new-tab",
                "plus",
                tr("新建 Key 标签页"),
                MUTED,
                cx,
                |s, w, c| s.intent(Intent::New(String::new()), w, c),
            ));
        col().size_full().child(bar).child(
            div()
                .id(("key-content", self.page.id))
                .min_h_0()
                .flex_1()
                .child(self.detail(cx)),
        )
    }
    pub(super) fn ttl_chip(&self, key: Vec<u8>, cx: &mut Cx) -> Stateful<Div> {
        let time = self.page.expiry.unwrap_or_else(|| ExpiryClock::new(-1));
        let color = if time.urgent() { AMBER } else { MUTED };
        clickable("edit-ttl", cx, move |s, w, c| {
            s.menu_action(MenuAction::Ttl, key.clone(), w, c)
        })
        .h(px(23.))
        .px(px(7.))
        .rounded(px(5.))
        .gap(px(5.))
        .hover(|s| s.bg(palette::rgb(HOVER)))
        .child(glyph("timer", 13., color))
        .child(muted(format!("TTL  {}", time.label())).text_color(palette::rgb(color)))
        .child(glyph("chevron-down", 11., color))
        .tooltip(|w, c| Tooltip::new(tr("管理过期时间")).build(w, c))
    }
    pub(super) fn menu_view(&self, menu: &Popup, window: &Window, cx: &mut Cx) -> Div {
        use MenuAction::*;
        let folder = menu.kind == PopupKind::Folder;
        let star = || {
            let favorite = if folder {
                Item::Folder(menu.target.clone())
            } else {
                Item::Key(menu.target.clone())
            };
            if self.shelf.library.favorites.contains(&favorite) {
                (Favorite(folder), "star-off", tr("取消收藏"))
            } else {
                (
                    Favorite(folder),
                    "star",
                    if folder {
                        tr("收藏目录")
                    } else {
                        tr("收藏 Key")
                    },
                )
            }
        };
        let mut values = Vec::new();
        let items: &[(_, _, _)] = if menu.kind == PopupKind::Browser {
            values = browser_actions(
                self.keys.layout(),
                self.keys.descending(),
                self.tools.selecting,
            );
            &values
        } else if menu.kind == PopupKind::Document {
            &[
                (Reveal, "folder-open", tr("在键浏览器中定位")),
                (DeleteDocument, "trash", tr("删除整个 Key")),
            ]
        } else if menu.kind == PopupKind::Preview {
            for (mode, name) in inspect::Mode::ALL {
                if mode != inspect::Mode::Raw {
                    values.push((
                        Decode(mode),
                        "scan-eye",
                        if mode == inspect::Mode::Auto {
                            tr("自动识别")
                        } else {
                            tr(name)
                        },
                    ));
                }
            }
            values.push((Pin, "pin", tr("固定当前值为基准")));
            if self.pinned.is_some() {
                values.push((Unpin, "x", tr("取消固定")));
            }
            values.push((Compare, "git-compare", tr("对比数据…")));
            &values
        } else if folder {
            &[
                (NewHere, "folder-plus", tr("在此新建 Key")),
                star(),
                (CopyName, "copy", tr("复制目录前缀")),
                (Filter, "folder-search", tr("只看此目录")),
                (SelectFolder, "list-checks", tr("选中已加载的 Key")),
                (Transfer(true), "copy-plus", tr("跨实例复制已加载项…")),
                (Expand, "chevrons-up-down", tr("展开所有子目录")),
                (Collapse, "chevrons-down-up", tr("折叠此目录")),
            ]
        } else {
            &[
                (Open, "panel-top-open", tr("打开标签页")),
                star(),
                (CopyName, "copy", tr("复制 Key 名称")),
                (Rename, "pencil", tr("重命名")),
                (Clone, "copy-plus", tr("复制 Key 到…")),
                (Transfer(false), "database", tr("跨实例复制…")),
                (Ttl, "timer", tr("管理 TTL")),
                (Delete, "trash", tr("删除 Key")),
            ]
        };
        let size = window.viewport_size();
        let width = px(222.);
        let height = px(57. + items.len() as f32 * 32.);
        // Toolbar menus align with the button. Context menus follow the pointer.
        let left = match menu.kind {
            PopupKind::Key | PopupKind::Folder => menu.position.x,
            _ => menu.position.x - width,
        };
        let x = left.min(size.width - width - px(8.)).max(px(8.));
        let y = menu
            .position
            .y
            .min(size.height - height - px(8.))
            .max(px(8.));
        let mut menu_box = col()
            .absolute()
            .left(x)
            .top(y)
            .w(width)
            .p(px(5.))
            .rounded(px(9.))
            .bg(palette::rgb(0x222630))
            .border_1()
            .border_color(palette::rgb(LINE))
            .shadow_xl()
            .on_mouse_down(MouseButton::Left, |_, _, c| c.stop_propagation())
            .child(
                muted(if menu.kind == PopupKind::Browser {
                    tr("键浏览器").into()
                } else if menu.kind == PopupKind::Preview {
                    tr("只读预览").into()
                } else {
                    display_key(&menu.target)
                })
                .truncate()
                .px_2()
                .py_1(),
            )
            .child(div().h(px(1.)).my_1().bg(palette::rgb(LINE)));
        for (i, &(action, icon, title)) in items.iter().enumerate() {
            let key = menu.target.clone();
            let color = if matches!(action, Delete | DeleteDocument) {
                RED
            } else {
                FG
            };
            if matches!(
                action,
                Delete | DeleteDocument | QuickOpen | ReverseSort | Expand | Pin
            ) {
                menu_box = menu_box.child(div().h(px(1.)).my_1().bg(palette::rgb(LINE)));
            }
            menu_box = menu_box.child(
                clickable(format!("key-menu-{i}"), cx, move |s, w, c| {
                    s.menu_action(action, key.clone(), w, c)
                })
                .h(px(32.))
                .w_full()
                .rounded(px(5.))
                .px_2()
                .gap(px(10.))
                .text_size(px(13.))
                .text_color(palette::rgb(color))
                .hover(|s| s.bg(palette::rgb(0x344361)))
                .child(glyph(
                    icon,
                    15.,
                    if matches!(action, Delete | DeleteDocument) {
                        RED
                    } else {
                        0xbdc9e0
                    },
                ))
                .child(title),
            );
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, _, c| {
                    s.popup = None;
                    c.stop_propagation();
                    c.notify()
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|s, _, _, c| {
                    s.popup = None;
                    c.stop_propagation();
                    c.notify()
                }),
            )
            .child(menu_box)
    }
    fn time_options(&self, d: &KeyDialog, cx: &mut Cx) -> Div {
        use TimeMode::*;
        let mode = d.mode;
        let mut choices = segments();
        for (m, title) in [
            (After, tr("重新计时")),
            (Extend, tr("续期")),
            (At, tr("指定时间")),
            (Persist, tr("永久")),
        ] {
            choices = choices.child(
                segment(title, title, m == mode, cx, move |s, w, c| {
                    if s.pending.is_some() {
                        return;
                    }
                    if let Some(d) = &mut s.dialog
                        && d.mode != m
                    {
                        let prior = d.mode;
                        d.mode = m;
                        d.error = None;
                        if m != Persist {
                            let value = if m == At {
                                (chrono::Local::now() + chrono::Duration::hours(1))
                                    .format("%Y-%m-%d %H:%M:%S")
                                    .to_string()
                            } else if prior == At || prior == Persist {
                                "3600".to_string()
                            } else {
                                val(&d.input, c)
                            };
                            set(&d.input, value.clone(), w, c);
                            d.input.update(c, |f, c| {
                                f.focus(w, c);
                                f.set_selected_range(0..value.len(), c);
                            });
                        } else {
                            w.focus(&s.focus, c);
                        }
                    }
                })
                .flex_1(),
            );
        }
        let current = d
            .time
            .map(|clock| clock.label())
            .unwrap_or_else(|| tr("读取中…").into());
        let mut form = col()
            .gap_3()
            .child(
                row()
                    .gap_2()
                    .child(muted(tr("当前剩余")))
                    .child(label(current).text_color(palette::rgb(BLUE))),
            )
            .child(choices);
        let value = val(&d.input, cx);
        if matches!(mode, After | Extend) {
            let mut presets = row().gap_2();
            for (title, seconds) in [
                (tr("5 分钟"), "300"),
                (tr("1 小时"), "3600"),
                (tr("1 天"), "86400"),
                (tr("7 天"), "604800"),
            ] {
                presets = presets.child(
                    btn(title, title, value == seconds, cx, move |s, w, c| {
                        if s.pending.is_none()
                            && let Some(d) = &s.dialog
                        {
                            set(&d.input, seconds, w, c);
                        }
                    })
                    .flex_1(),
                );
            }
            form = form.child(presets);
        }
        if mode != Persist {
            form = form.child(
                row()
                    .gap_2()
                    .child(
                        div().flex_1().child(
                            Input::new(&d.input)
                                .readonly(self.pending.is_some())
                                .font_family(MONO),
                        ),
                    )
                    .child(muted(if mode == At {
                        tr("本地时间")
                    } else {
                        tr("秒")
                    })),
            );
        }
        form.child(muted(match mode {
            After => tr("从提交时开始倒计时，将替换原来的过期时间。"),
            Extend => tr("在服务器当前剩余时间上增加时长。永久 Key 无需续期。"),
            At => tr("使用本机时区，格式为 YYYY-MM-DD HH:mm:ss。"),
            Persist => tr("移除过期时间，保留现有内容。"),
        }))
    }
    pub(super) fn key_dialog_view(&self, d: &KeyDialog, cx: &mut Cx) -> Div {
        let (icon, title, submit) = match d.action {
            MenuAction::Rename => ("pencil", tr("重命名 Key"), tr("确认重命名")),
            MenuAction::Clone => ("copy-plus", tr("复制 Key"), tr("确认复制")),
            _ => ("timer", tr("管理 TTL"), tr("应用")),
        };
        let pending = self.pending.is_some();
        let mut card = col()
            .w(px(464.))
            .bg(palette::rgb(PANEL))
            .rounded_xl()
            .shadow_xl()
            .border_1()
            .border_color(palette::rgb(LINE))
            .gap_4()
            .p_5()
            .child(
                row()
                    .gap_2()
                    .child(glyph(icon, 18., BLUE))
                    .child(heading(title))
                    .child(spacer())
                    .when_some(self.active.as_ref(), |r, p| {
                        r.child(muted(format!("{}  /  DB {}", p.name, p.db)).truncate())
                    }),
            )
            .child(
                mono(display_key(&d.key))
                    .bg(palette::rgb(CODE))
                    .rounded_md()
                    .p_3()
                    .truncate()
                    .text_color(palette::rgb(BLUE)),
            );
        if d.action == MenuAction::Ttl {
            card = card.child(self.time_options(d, cx));
        } else {
            if let Some(field) = &d.db {
                let other = key_ops::database(&val(field, cx)).is_ok_and(|db| db != d.source_db);
                card = card.child(
                    row()
                        .gap_2()
                        .child(label(tr("目标 DB")))
                        .child(div().w(px(84.)).child(Input::new(field).readonly(pending)))
                        .child(muted(if other {
                            tr("同一实例 · 跨库复制")
                        } else {
                            tr("当前库")
                        }))
                        .child(spacer())
                        .when(
                            other
                                && std::str::from_utf8(&d.key)
                                    .is_ok_and(|v| !v.chars().any(char::is_control)),
                            |r| {
                                r.child(btn(
                                    "same-name",
                                    tr("沿用原名"),
                                    false,
                                    cx,
                                    |s, w, c| {
                                        if s.pending.is_none()
                                            && let Some(d) = &s.dialog
                                            && let Ok(name) = std::str::from_utf8(&d.key)
                                        {
                                            set(&d.input, name, w, c);
                                        }
                                    },
                                ))
                            },
                        ),
                );
            }
            card = card.child(
                col()
                    .gap_2()
                    .child(label(tr("目标 Key 名称")))
                    .child(Input::new(&d.input).font_family(MONO).readonly(pending))
                    .child(muted(if d.action == MenuAction::Clone {
                        tr("复制服务器上的内容和 TTL，不包含本地草稿。同名时停止。")
                    } else {
                        tr("保留 TTL 和打开的草稿。同名时停止。")
                    })),
            );
        }
        if let Some(err) = &d.error {
            card = card.child(muted(preview(err, 160)).text_color(palette::rgb(RED)));
        }
        card = card.child(
            row()
                .justify_end()
                .gap_2()
                .child(btn("key-cancel", tr("取消"), false, cx, |s, w, c| {
                    if s.pending.is_none() {
                        s.dialog = None;
                        w.focus(&s.focus, c);
                    }
                }))
                .child(btn(
                    "key-submit",
                    if pending { tr("提交中…") } else { submit },
                    true,
                    cx,
                    |s, _, c| s.submit_dialog(c),
                )),
        );
        col()
            .absolute()
            .inset_0()
            .justify_center()
            .items_center()
            .bg(rgba(0x060a12b0))
            .occlude()
            .child(card)
    }
}

#[cfg(test)]
mod tests {
    use super::{Layout, MenuAction::*, browser_actions, tab_caption};
    #[test]
    fn browser_menu_only_offers_relevant_actions() {
        let tree = browser_actions(Layout::Tree, false, false);
        let flat = browser_actions(Layout::Flat, true, true);
        for (menu, active) in [(&tree, TreeView), (&flat, FlatView)] {
            assert_eq!(menu.iter().filter(|i| i.1 == "check").count(), 1);
            assert!(menu.iter().any(|i| i.0 == active && i.1 == "check"));
        }
        assert!(tree.iter().any(|i| i.0 == ExpandAll));
        assert!(tree.iter().any(|i| i.0 == CollapseAll));
        assert!(tree.iter().any(|i| i.0 == StartSelection));
        assert!(
            !flat
                .iter()
                .any(|i| matches!(i.0, StartSelection | ExpandAll | CollapseAll))
        );
        for menu in [&tree, &flat] {
            assert!(menu.iter().all(|i| !matches!(i.0, Delete | DeleteDocument)));
            assert!(menu.iter().any(|i| i.0 == QuickOpen));
        }
        let sort_icon = |items: &[(super::MenuAction, &'static str, &'static str)]| {
            items.iter().find(|i| i.0 == ReverseSort).unwrap().1
        };
        assert_ne!(sort_icon(&tree), sort_icon(&flat));
    }
    #[test]
    fn tab_caption_keeps_unicode_suffix() {
        assert_eq!(tab_caption("user:42"), "user:42");
        assert_eq!(
            tab_caption("订单:customer:pending:12345"),
            "订单:cus…nding:12345"
        );
    }
}
