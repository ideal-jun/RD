use super::*;
use crate::databases::{Options, Picker};
use desk_core::i18n::tr;
use desk_core::tf;

impl Desk {
    pub(super) fn db_badge(&self, p: &Profile, cx: &mut Cx) -> AnyElement {
        if p.mode == Mode::Cluster {
            return muted("DB 0")
                .id("cluster-db")
                .tooltip(|w, c| Tooltip::new(tr("Cluster 仅支持 DB 0")).build(w, c))
                .into_any_element();
        }
        clickable("current-db", cx, |s, w, c| s.open_databases(w, c))
            .rounded_md()
            .h(px(26.))
            .px_2()
            .gap_1()
            .bg(palette::rgb(if self.db_picker.is_some() {
                SELECT
            } else {
                CTRL
            }))
            .hover(|r| r.bg(palette::rgb(HOVER)))
            .child(
                mono(format!("DB {}", p.db))
                    .text_size(px(12.))
                    .whitespace_nowrap(),
            )
            .child(glyph("chevron-down", 12., MUTED))
            .when(self.db_picker.is_none(), |r| {
                r.tooltip(|w, c| Tooltip::new(tr("切换数据库")).build(w, c))
            })
            .into_any_element()
    }
    fn database_option(&self, db: u32, cx: &mut Cx) -> Stateful<Div> {
        let current = self.active.as_ref().is_some_and(|p| p.db == db);
        let dirty = self.db_dirty(db, self.uid, cx);
        let confirmed = self
            .db_picker
            .as_ref()
            .is_some_and(|p| matches!(p.options, Options::Range(_)));
        let keys = self
            .db_counts
            .as_ref()
            .and_then(|counts| counts.get(&db).copied().or_else(|| confirmed.then_some(0)));
        let tint = if current {
            BLUE
        } else if keys == Some(0) {
            MUTED
        } else {
            FG
        };
        clickable(format!("db-option-{db}"), cx, move |s, w, c| {
            s.choose_database(db, w, c)
        })
        .w_full()
        .h(px(31.))
        .rounded_md()
        .px(px(9.))
        .gap(px(8.))
        .when(current, |r| r.bg(palette::rgb(SELECT)))
        .hover(|r| r.bg(palette::rgb(HOVER)))
        .child(glyph(
            if current { "check" } else { "database" },
            13.,
            if current { BLUE } else { MUTED },
        ))
        .child(
            mono(format!("DB {db}"))
                .text_color(palette::rgb(tint))
                .text_size(px(12.)),
        )
        .when(dirty, |r| r.child(dot(AMBER)))
        .child(spacer())
        .when_some(keys, |r, n| {
            r.child(
                muted(if n == 0 {
                    tr("空").into()
                } else {
                    format!("{n} Key")
                })
                .text_size(px(11.))
                .truncate(),
            )
        })
    }
    pub(super) fn database_menu(&self, p: &Picker, cx: &mut Cx) -> Div {
        let overlay = div()
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|s, _, w, c| {
                    s.dismiss_databases(w, c);
                    c.stop_propagation();
                    c.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|s, _, w, c| {
                    s.dismiss_databases(w, c);
                    c.stop_propagation();
                    c.notify();
                }),
            );
        let count = p.options.len();
        let title = match p.options {
            Options::Range(n) => tf!("{n} 个库", "{n} DBs"),
            Options::Known(_) => tr("已知库").into(),
            Options::Loading => tr("加载中…").into(),
        };
        let mut card = col()
            .absolute()
            .right(px(if self.active.as_ref().is_some_and(|p| p.production) {
                176.
            } else {
                84.
            }))
            .top(px(48.))
            .w(px(244.))
            .p(px(6.))
            .gap(px(5.))
            .bg(palette::rgb(PANEL))
            .rounded(px(9.))
            .border_1()
            .border_color(palette::rgb(LINE))
            .shadow_xl()
            .on_mouse_down(MouseButton::Left, |_, _, c| c.stop_propagation())
            .child(
                row()
                    .h(px(24.))
                    .px(px(6.))
                    .child(label(tr("切换数据库")).text_size(px(12.)))
                    .child(spacer())
                    .child(muted(title).text_size(px(11.))),
            )
            .child(
                div().px(px(2.)).child(
                    Input::new(&p.input)
                        .prefix(glyph("search", 13., MUTED))
                        .readonly(p.pending.is_some())
                        .text_size(px(12.))
                        .h(px(29.))
                        .cleanable(true)
                        .suffix(
                            tool(
                                "jump-db",
                                "corner-down-left",
                                tr("跳转到指定 DB"),
                                MUTED,
                                cx,
                                |s, w, c| s.jump_to_database(w, c),
                            )
                            .size(px(18.)),
                        ),
                ),
            );
        let typed = val(&p.input, cx);
        let mut error = p.error.clone();
        if !typed.trim().is_empty() {
            match key_ops::database(&typed).and_then(|db| p.options.validate(db).map(|_| db)) {
                Ok(db) => card = card.child(self.database_option(db, cx)),
                Err(e) => error = Some(e.to_string()),
            }
        } else if count > 0 {
            let list = uniform_list(
                ("database-options", self.uid as usize),
                count,
                cx.processor(|s, range: std::ops::Range<usize>, _, cx| {
                    range
                        .filter_map(|i| {
                            let db = s.db_picker.as_ref()?.options.at(i)?;
                            Some(s.database_option(db, cx))
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&p.scroll)
            .w_full()
            .h(px(count.min(8) as f32 * 31.));
            card = card.child(list);
        }
        if let Some(message) = error {
            card = card.child(
                muted(message)
                    .px_1()
                    .py_1()
                    .text_color(palette::rgb(RED))
                    .truncate(),
            );
        } else if let Some(db) = p.pending {
            card = card.child(muted(tf!("正在切换到 DB {db}…", "Switching to DB {db}…")).px_1());
        } else if matches!(p.options, Options::Known(_)) {
            card = card.child(
                muted(tr("库数量未知，可输入编号切换"))
                    .text_size(px(11.))
                    .px_1()
                    .py_1(),
            );
        } else if typed.trim().is_empty() && count > 8 {
            card = card.child(
                row()
                    .justify_center()
                    .gap_1()
                    .h(px(18.))
                    .child(glyph("chevrons-up-down", 12., MUTED))
                    .child(muted(tr("滚动查看更多")).text_size(px(11.))),
            );
        }
        overlay.child(card)
    }
}
