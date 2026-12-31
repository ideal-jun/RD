use super::navigation::display_key;
use super::*;
use crate::{library::Section, palette::Choice};
use desk_core::i18n::tr;
use desk_core::tf;

fn metadata(item: &Item) -> (&'static str, u32, String) {
    match item {
        Item::Key(key) => ("key-round", BLUE, display_key(key)),
        Item::Folder(prefix) => ("folder", AMBER, display_key(prefix)),
        Item::Query(text) => ("square-terminal", GREEN, text.clone()),
    }
}
impl Desk {
    pub(super) fn theme_picker(&self, cx: &mut Cx) -> Div {
        let mut card = col()
            .absolute()
            .right(px(10.))
            .top(px(47.))
            .w(px(172.))
            .p_1()
            .gap_1()
            .bg(palette::rgb(PANEL))
            .rounded_lg()
            .shadow_lg()
            .border_1()
            .border_color(palette::rgb(LINE))
            .on_mouse_down(MouseButton::Left, |_, _, c| c.stop_propagation())
            .child(muted(tr("外观主题")).ml_2().mt_1());
        for choice in [Choice::Dark, Choice::Light, Choice::System] {
            let on = choice == self.theme;
            let tint = if on { BLUE } else { MUTED };
            card = card.child(
                clickable(choice.key(), cx, move |s, w, c| {
                    s.change_theme(choice, w, c)
                })
                .h(px(33.))
                .px_2()
                .gap_2()
                .rounded_md()
                .when(on, |r| r.bg(palette::rgb(SELECT)))
                .hover(|r| r.bg(palette::rgb(HOVER)))
                .child(glyph(choice.icon(), 15., tint))
                .child(choice.label())
                .child(spacer())
                .when(on, |r| r.child(glyph("check", 14., BLUE))),
            );
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, _, c| {
                    s.theme_menu = false;
                    c.stop_propagation();
                    c.notify();
                }),
            )
            .child(card)
    }
    pub(super) fn open_section(
        &mut self,
        section: Section,
        kind: usize,
        w: &mut Window,
        c: &mut Cx,
    ) {
        self.tools.show_searches = false;
        if section != Section::Keys {
            self.tools.clear_selection();
        }
        self.tab = Tab::Data;
        self.shelf.section = section;
        self.shelf.kind = kind;
        set(&self.shelf.filter, "", w, c);
        w.focus(&self.focus, c);
    }
    pub(super) fn shelf_tabs(&self, c: &mut Cx) -> Div {
        let mut group = row()
            .mx_3()
            .mb_2()
            .p(px(3.))
            .rounded_md()
            .bg(palette::rgb(CODE))
            .border_1()
            .border_color(palette::rgb(EDGE))
            .gap_1()
            .flex_shrink_0();
        for (section, name, icon) in [
            (Section::Keys, tr("全部"), "database"),
            (Section::Favorites, tr("收藏"), "star"),
            (Section::Recent, tr("历史"), "rotate-ccw-clock"),
        ] {
            let on = self.shelf.section == section;
            let color = if on { BLUE } else { MUTED };
            group = group.child(
                clickable(format!("shelf-{name}"), c, move |s, w, c| {
                    s.open_section(section, 0, w, c)
                })
                .flex_1()
                .h(px(26.))
                .gap_1()
                .text_size(px(12.))
                .text_color(palette::rgb(color))
                .justify_center()
                .rounded(px(5.))
                .when(on, |r| r.bg(palette::rgb(SELECT)))
                .when(!on, |r| r.hover(|r| r.bg(palette::rgb(HOVER))))
                .child(glyph(icon, 13., color))
                .child(name),
            );
        }
        group
    }
    fn open_saved_item(&mut self, item: Item, w: &mut Window, c: &mut Cx) {
        if self.active.is_none() {
            self.fail(tr("请先连接"));
            return;
        }
        match item {
            Item::Key(key) => self.intent(Intent::Key(key), w, c),
            Item::Folder(prefix) => {
                self.open_section(Section::Keys, 0, w, c);
                self.menu_action(key_ops::MenuAction::Filter, prefix, w, c);
            }
            Item::Query(line) => {
                self.tab = Tab::Console;
                self.console.recall.reset();
                self.fill_command(line, w, c);
                self.note(tr("已填入命令，按 Enter 执行"));
            }
        }
    }
    pub(super) fn library_panel(&self, c: &mut Cx) -> Div {
        let lib = &self.shelf.library;
        let recent = self.shelf.section == Section::Recent;
        let query = val(&self.shelf.filter, c).trim().to_lowercase();
        let items: Vec<_> = if recent {
            lib.recent.iter().map(|v| (&v.item, Some(v.at))).collect()
        } else {
            lib.favorites.iter().map(|x| (x, None)).collect()
        };
        let mut filters = row().gap_1().flex_shrink_0().px_3().py_2();
        for (i, name) in [tr("全部"), "Key", tr("目录"), tr("命令")]
            .into_iter()
            .enumerate()
        {
            let on = self.shelf.kind == i;
            filters = filters.child(
                clickable(format!("library-type-{i}"), c, move |d, _, _| {
                    d.shelf.kind = i
                })
                .flex_1()
                .h(px(25.))
                .rounded_md()
                .justify_center()
                .text_size(px(12.))
                .text_color(palette::rgb(if on { BLUE } else { MUTED }))
                .when(on, |r| r.bg(palette::rgb(SELECT)))
                .hover(|r| r.bg(palette::rgb(HOVER)))
                .child(name),
            );
        }
        let mut list = col()
            .id(("library-items", self.uid as usize))
            .flex_1()
            .px_2()
            .gap_1()
            .overflow_y_scroll();
        let mut count = 0;
        for (i, (item, time)) in items.into_iter().enumerate() {
            let kind = match item {
                Item::Key(_) => 1,
                Item::Folder(_) => 2,
                Item::Query(_) => 3,
            };
            if self.shelf.kind != 0 && self.shelf.kind != kind {
                continue;
            }
            let (icon, color, name) = metadata(item);
            if !query.is_empty() && !name.to_lowercase().contains(&query) {
                continue;
            }
            count += 1;
            let is_star = lib.favorites.contains(item);
            let info = match item {
                Item::Key(_) => "Key",
                Item::Folder(_) => tr("目录"),
                Item::Query(_) => tr("命令 · 点击回填"),
            };
            let when = time
                .and_then(chrono::DateTime::from_timestamp_millis)
                .map(|dt| {
                    dt.with_timezone(&chrono::Local)
                        .format("%m-%d %H:%M")
                        .to_string()
                });
            let subtitle = when.map_or_else(|| info.to_owned(), |date| format!("{info}   {date}"));
            let open = item.clone();
            let fav = item.clone();
            let remove = item.clone();
            let selected = matches!(item,Item::Key(k) if self.page.key.as_ref()==Some(k));
            list = list.child(
                row()
                    .rounded_md()
                    .px_1()
                    .gap_1()
                    .h(px(49.))
                    .flex_shrink_0()
                    .when(selected, |r| r.bg(palette::rgb(SELECT)))
                    .hover(|r| r.bg(palette::rgb(HOVER)))
                    .child(
                        clickable(format!("saved-item-{i}"), c, move |d, w, c| {
                            d.open_saved_item(open.clone(), w, c)
                        })
                        .pl_1()
                        .h_full()
                        .flex_1()
                        .gap_2()
                        .child(glyph(icon, 14., color))
                        .child(
                            col()
                                .flex_1()
                                .gap_1()
                                .child(mono(preview(&name, 125)).truncate().text_size(px(12.)))
                                .child(muted(subtitle).truncate().text_size(px(10.))),
                        )
                        .tooltip(move |w, c| Tooltip::new(name.clone()).build(w, c)),
                    )
                    .child(
                        clickable(format!("toggle-item-{i}"), c, move |s, _, _| {
                            s.favorite(fav.clone())
                        })
                        .size(px(23.))
                        .justify_center()
                        .rounded_md()
                        .hover(|r| r.bg(palette::rgb(CTRL)))
                        .child(glyph(
                            if is_star { "star-fill" } else { "star" },
                            14.,
                            if is_star { AMBER } else { MUTED },
                        ))
                        .tooltip(move |w, c| {
                            Tooltip::new(if is_star {
                                tr("取消收藏")
                            } else {
                                tr("添加收藏")
                            })
                            .build(w, c)
                        }),
                    )
                    .when(recent, |r| {
                        r.child(
                            clickable(format!("forget-{i}"), c, move |s, _, _| {
                                s.shelf.library.recent.retain(|v| v.item != remove);
                                s.persist_library();
                            })
                            .size(px(20.))
                            .justify_center()
                            .child(glyph("x", 13., MUTED))
                            .tooltip(|w, c| Tooltip::new(tr("移除此条记录")).build(w, c)),
                        )
                    }),
            );
        }
        if count == 0 {
            let hint = if !query.is_empty() || self.shelf.kind != 0 {
                tr("没有匹配的记录")
            } else if recent {
                tr("打开 Key 或执行常用查询后，会在这里显示最近记录。")
            } else {
                tr("点击 Key 旁的星标，或右键收藏目录。也可在控制台收藏常用查询。")
            };
            list = list.child(
                col()
                    .items_center()
                    .pt_6()
                    .px_4()
                    .gap_3()
                    .child(glyph(
                        if recent { "rotate-ccw-clock" } else { "star" },
                        24.,
                        MUTED,
                    ))
                    .child(muted(hint).line_height(px(19.))),
            );
        }
        let persistent = self.is_saved() && self.store.is_some();
        col()
            .flex_1()
            .child(
                div().px_3().child(
                    Input::new(&self.shelf.filter)
                        .cleanable(true)
                        .prefix(glyph("search", 14., MUTED)),
                ),
            )
            .child(filters)
            .child(list)
            .child(
                row()
                    .h(px(40.))
                    .px_3()
                    .gap_1()
                    .border_t_1()
                    .border_color(palette::rgb(EDGE))
                    .child(
                        muted(tf!(
                            "{count} 项  ·  {}",
                            "{count} items  ·  {}",
                            if persistent {
                                tr("保存在本机")
                            } else {
                                tr("仅本次连接")
                            }
                        ))
                        .text_size(px(11.))
                        .truncate(),
                    )
                    .child(spacer())
                    .when(recent && !lib.recent.is_empty(), |r| {
                        r.child(tool(
                            "forget-all",
                            "trash",
                            tr("清空此连接的历史记录"),
                            MUTED,
                            c,
                            |s, _, _| s.confirm = Some(Confirm::ClearHistory),
                        ))
                    }),
            )
    }
    pub(super) fn favorite_button(
        &self,
        id: &'static str,
        item: Item,
        c: &mut Cx,
    ) -> Stateful<Div> {
        let yes = self.shelf.library.favorites.contains(&item);
        tool(
            id,
            if yes { "star-fill" } else { "star" },
            if yes {
                tr("取消收藏")
            } else {
                tr("添加到收藏")
            },
            if yes { AMBER } else { MUTED },
            c,
            move |s, _, _| s.favorite(item.clone()),
        )
    }
}
