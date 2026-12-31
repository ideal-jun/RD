//! Collection detail and the read-only reference above an addition draft.
use super::*;
use crate::rows::Append;
use desk_core::i18n::tr;
use desk_core::tf;

const MEMBER_HEIGHT: Pixels = px(30.);

// SCAN cursors are opaque. Keep successful page boundaries, never cached values.
#[derive(Default)]
pub(crate) struct PageHistory(Vec<(u64, String)>);

impl PageHistory {
    pub(crate) fn record(&mut self, previous: Option<&Document>, next: &Document) {
        if previous.is_some_and(|d| {
            d.key == next.key
                && d.kind == next.kind
                && d.cursor == next.cursor
                && d.mode == next.mode
                && d.filter == next.filter
        }) {
            return; // Refresh keeps the current cursor chain.
        }
        let Some(previous) = previous.filter(|d| {
            next.cursor != 0 && d.key == next.key && d.kind == next.kind && d.mode == next.mode
        }) else {
            self.0.clear();
            return;
        };
        if self.0.last().is_some_and(|(i, _)| *i == next.cursor) {
            self.0.pop();
        } else if previous.next == Some(next.cursor) {
            self.0.push((previous.cursor, previous.filter.clone()));
        } else {
            self.0.clear();
        }
    }

    pub(crate) fn applied_filter<'a>(&'a self, d: &'a Document) -> &'a str {
        // XRANGE advances via message IDs. Keep the user's range unchanged
        // while using the actual page boundary for the next read.
        if d.kind != "stream" {
            return &d.filter;
        }
        if d.mode == MemberMode::Browse {
            return "";
        }
        self.0.first().map_or(&d.filter, |(_, f)| f)
    }

    fn previous(&self, d: &Document) -> Option<(u64, String)> {
        self.0
            .last()
            .cloned()
            .or_else(|| d.previous_offset().map(|i| (i, d.filter.clone())))
    }
}

fn page_caption(d: &Document) -> String {
    if d.mode == MemberMode::Exact {
        return if let Some((ascending, descending)) = d.ranks {
            tf!(
                "高分第 {descending} 名 · 低分第 {ascending} 名",
                "Rank · High {descending} · Low {ascending}"
            )
        } else if d.rows.is_empty() {
            tr("未找到").into()
        } else if d.kind == "set" {
            tr("成员存在").into()
        } else {
            tr("精确匹配").into()
        };
    }
    if d.mode == MemberMode::Value {
        return tf!("本批匹配 {} 项", "{} matches", d.rows.len());
    }
    if matches!(d.kind.as_str(), "list" | "zset") && !d.rows.is_empty() {
        return tf!(
            "第 {}–{} 项",
            "Items {}–{}",
            d.cursor + 1,
            d.cursor + d.rows.len() as u64
        );
    }
    if matches!(d.kind.as_str(), "hash" | "set") && !d.filter.is_empty() {
        return tf!("本批匹配 {} 项", "{} matches", d.rows.len());
    }
    tf!("本批 {} 项", "{} items", d.rows.len())
}

fn hint(kind: &str, mode: MemberMode) -> &'static str {
    match (kind, mode) {
        ("hash", MemberMode::Exact) => tr("完整字段名"),
        ("set", MemberMode::Exact) => tr("完整成员名"),
        ("hash" | "list", MemberMode::Value) => tr("值包含的文本"),
        ("hash", _) => tr("字段模式，如 user:* 或 =精确字段"),
        ("set", _) => tr("成员模式，如 user:* 或 =精确成员"),
        ("zset", _) => tr("输入成员名，查分数和排名"),
        ("list", _) => tr("索引，从 0 开始，-1 为末项"),
        ("stream", _) => tr("起始 ID [结束 ID]，支持毫秒时间戳"),
        _ => tr("JSON 路径，如 .shipping.city"),
    }
}

impl Page {
    pub(crate) fn sync_filter(&mut self, d: &Document, w: &mut Window, cx: &mut App) {
        self.mode = d.mode;
        let query = self.pages.applied_filter(d);
        self.filter.update(cx, |field, c| {
            field.set_placeholder(hint(&d.kind, d.mode), w, c);
            if field.value().as_ref() != query {
                field.set_value(query.to_string(), w, c);
            }
        });
    }
    pub(crate) fn member_query(&self, kind: &str, c: &App) -> (MemberMode, String) {
        let text = val(&self.filter, c);
        if text.is_empty() {
            return (
                if kind == "zset" && self.mode == MemberMode::Descending {
                    MemberMode::Descending
                } else {
                    MemberMode::Browse
                },
                text,
            );
        }
        match kind {
            "hash" | "set" if self.mode == MemberMode::Browse && text.starts_with('=') => {
                (MemberMode::Exact, text[1..].into())
            }
            "list" if self.mode != MemberMode::Value => (MemberMode::Exact, text),
            "zset" => (MemberMode::Exact, text),
            "stream" => (MemberMode::Range, text),
            _ => (self.mode, text),
        }
    }
}

impl Desk {
    pub(super) fn member_search(&self, d: &Document, cx: &mut Cx) -> Div {
        use MemberMode::*;
        let choices: &[(MemberMode, &str)] = match d.kind.as_str() {
            "hash" => &[(Browse, tr("模式")), (Exact, tr("字段")), (Value, tr("值"))],
            "set" => &[(Browse, tr("模式")), (Exact, tr("成员"))],
            "list" => &[(Exact, tr("索引")), (Value, tr("值"))],
            _ => &[],
        };
        let mut bar = row().flex_shrink_0().gap_2();
        if !choices.is_empty() {
            let mode = if d.kind == "list" && self.page.mode == Browse {
                Exact
            } else {
                self.page.mode
            };
            let mut modes = segments();
            for &(choice, title) in choices {
                modes = modes.child(
                    segment(title, title, mode == choice, cx, move |s, w, c| {
                        let Some(d) = &s.page.doc else { return };
                        let placeholder = hint(&d.kind, choice);
                        s.page.mode = choice;
                        s.page.filter.update(c, |field, c| {
                            field.set_placeholder(placeholder, w, c);
                            field.focus(w, c);
                            field.set_selected_range(0..field.value().len(), c);
                        });
                    })
                    .px_2(),
                );
            }
            bar = bar.child(modes.flex_shrink_0());
        }
        if d.kind == "zset" {
            let key = d.key.clone();
            let desc = d.mode == Descending;
            bar = bar.child(
                btn(
                    "order-zset",
                    if desc {
                        tr("高分在前")
                    } else {
                        tr("低分在前")
                    },
                    false,
                    cx,
                    move |s, w, c| {
                        s.intent(
                            Intent::Open(
                                key.clone(),
                                0,
                                String::new(),
                                if desc { Browse } else { Descending },
                            ),
                            w,
                            c,
                        );
                    },
                )
                .px_2()
                .child(glyph(
                    if desc { "arrow-down" } else { "arrow-up" },
                    13.,
                    BLUE,
                )),
            );
        }
        bar.child(
            div().flex_1().min_w_0().child(
                Input::new(&self.page.filter)
                    .prefix(glyph("search", 14., MUTED))
                    .text_size(px(12.))
                    .cleanable(true),
            ),
        )
        .child(
            btn("find-member", tr("查询"), false, cx, |s, w, c| {
                s.intent(Intent::Reload, w, c)
            })
            .px_2(),
        )
        .when(
            !d.filter.is_empty() && (d.kind != "stream" || d.mode == Range),
            |bar| {
                let key = d.key.clone();
                bar.child(
                    btn("reset-members", tr("全部"), false, cx, move |s, w, c| {
                        s.intent(Intent::Open(key.clone(), 0, String::new(), Browse), w, c)
                    })
                    .px_2(),
                )
            },
        )
    }

    fn edit_hash_cell(&mut self, i: usize, w: &mut Window, cx: &mut Cx) {
        if i != self.page.selected
            || self.pending.is_some()
            || self.confirm.is_some()
            || self.locked
        {
            return;
        }
        let Some(d) = &self.page.doc else { return };
        if d.kind != "hash" || d.truncated || d.rows.get(i).is_none_or(|r| r.binary) {
            return;
        }
        let text = self.page.text(cx);
        if self.page.presentation.is_some() || text.contains(['\n', '\r']) || text.len() > 16384 {
            self.page.hash_expanded = true;
            self.page.editor.update(cx, |e, c| e.focus(w, c));
            self.note(tr("已在下方编辑器打开完整字段值"));
            return;
        }
        let input = input(&text, tr("空字符串"), false, w, cx);
        cx.subscribe(&input, |s, field, event: &InputEvent, c| {
            if s.page.inline.as_ref() != Some(&field) || s.tab != Tab::Data {
                return;
            }
            match event {
                InputEvent::PressEnter { .. }
                    if s.pending.is_none()
                        && s.confirm.is_none()
                        && s.dialog.is_none()
                        && s.inspector.is_none()
                        && s.tools.sheet.is_none() =>
                {
                    s.submit(Edit::Update, c)
                }
                _ => {}
            }
            c.notify()
        })
        .detach();
        input.update(cx, |f, c| {
            f.focus(w, c);
            f.set_selected_range(0..text.len(), c);
        });
        self.page.inline = Some(input);
        cx.notify();
    }
    pub(super) fn expand_hash(&mut self, w: &mut Window, c: &mut Cx) {
        if self.pending.is_some() {
            return;
        }
        let Some(field) = self.page.inline.take() else {
            return;
        };
        self.page.hash_expanded = true;
        let text = val(&field, c);
        if text.trim_start().starts_with(['{', '['])
            && let Ok(view) = json::Presentation::new(text.clone())
        {
            self.show_json(view, w, c);
        } else {
            self.write(text, w, c);
        }
        self.page.editor.update(c, |e, c| e.focus(w, c));
    }
    pub(crate) fn reset_member_scroll(&mut self, selected: usize) {
        self.page.member_scroll = UniformListScrollHandle::new();
        if selected > 0 {
            self.page
                .member_scroll
                .scroll_to_item(selected, ScrollStrategy::Center);
        }
    }

    pub(super) fn member_controls(&self, d: &Document, cx: &mut Cx) -> Div {
        let mut controls = row()
            .gap_2()
            .flex_shrink_0()
            .child(muted(page_caption(d)).truncate());
        let mode = d.mode;
        let previous = self.page.pages.previous(d);
        if d.cursor != 0 && !matches!(previous, Some((0, _))) {
            let k = d.key.clone();
            let filter = self
                .page
                .pages
                .0
                .first()
                .map(|(_, f)| f.clone())
                .unwrap_or_else(|| d.filter.clone());
            controls = controls.child(tool(
                "first",
                "chevrons-left",
                tr("首批"),
                MUTED,
                cx,
                move |s, w, c| s.intent(Intent::Open(k.clone(), 0, filter.clone(), mode), w, c),
            ))
        }
        if d.cursor != 0
            && let Some((cursor, filter)) = previous
        {
            let key = d.key.clone();
            controls = controls.child(
                btn("previous", tr("上一批"), false, cx, move |s, w, c| {
                    s.intent(
                        Intent::Open(key.clone(), cursor, filter.clone(), mode),
                        w,
                        c,
                    )
                })
                .px_2(),
            );
        }
        if let Some(next) = d.next {
            let k = d.key.clone();
            let f = d.next_stream_id.as_ref().unwrap_or(&d.filter).clone();
            controls = controls.child(
                btn(
                    "next",
                    if mode == MemberMode::Value {
                        tr("继续查找")
                    } else {
                        tr("下一批")
                    },
                    false,
                    cx,
                    move |s, w, c| s.intent(Intent::Open(k.clone(), next, f.clone(), mode), w, c),
                )
                .px_2(),
            );
        }
        let list = d.kind == "list";
        controls
            .child(spacer())
            .when(
                d.kind == "hash"
                    && self.page.inline.is_none()
                    && self.page.find.is_none()
                    && !self.page.dirty(cx)
                    && !d.rows.is_empty(),
                |r| {
                    let expanded = self.page.hash_expanded;
                    r.child(tool(
                        "hash-editor",
                        if expanded {
                            "panel-bottom-close"
                        } else {
                            "panel-bottom-open"
                        },
                        if expanded {
                            tr("收起值预览")
                        } else {
                            tr("展开编辑")
                        },
                        if expanded { BLUE } else { MUTED },
                        cx,
                        move |s, w, c| {
                            s.page.hash_expanded = !expanded;
                            w.focus(&s.focus, c);
                        },
                    ))
                },
            )
            .when(d.kind == "hash", |r| {
                r.child(
                    btn("hash-grid", tr("表格编辑"), false, cx, |s, w, c| {
                        s.open_grid(w, c)
                    })
                    .px_2(),
                )
            })
            .when(list, |r| {
                r.child(
                    btn("head", tr("头部插入"), false, cx, |s, w, c| {
                        s.intent(Intent::Append(InsertAt::Head), w, c)
                    })
                    .px_2(),
                )
            })
            .child(
                btn("append", "", false, cx, |s, w, c| {
                    s.intent(Intent::Append(InsertAt::Tail), w, c)
                })
                .px_2()
                .child(glyph("plus", 14., BLUE))
                .child(if list {
                    tr("尾部插入")
                } else {
                    tr("批量添加")
                }),
            )
    }

    pub(super) fn members(&self, d: &Document, reference: bool, cx: &mut Cx) -> Div {
        let (name, value, width) = match d.kind.as_str() {
            "hash" => (tr("字段"), tr("值"), 0.36),
            "zset" => (tr("成员"), tr("分数"), 0.65),
            "list" => (tr("索引"), tr("值"), 0.18),
            "stream" => (tr("消息 ID"), tr("消息"), 0.42),
            _ => (tr("成员"), "", 1.),
        };
        let line = || row().px_3().gap_3().flex_shrink_0().h(MEMBER_HEIGHT);
        let header = line()
            .bg(palette::rgb(PANEL))
            .child(muted(name).w(relative(width)))
            .when(!value.is_empty(), |r| r.child(muted(value).flex_1()))
            .when(!reference && d.kind == "hash" && !self.locked, |r| {
                r.child(muted(tr("双击编辑值")).text_size(px(11.)))
            });
        let body = if d.rows.is_empty() {
            row()
                .justify_center()
                .py_3()
                .child(muted(if d.next.is_some() {
                    tr("本批没有匹配项，可继续查找")
                } else if d.mode == MemberMode::Exact && d.kind == "set" {
                    tr("该成员不在集合中")
                } else if d.cursor != 0 {
                    tr("本批没有匹配项，已到末尾")
                } else {
                    tr("没有匹配项")
                }))
                .into_any_element()
        } else {
            // A compact Redis collection may return many more rows than COUNT.
            uniform_list(
                ("members", self.page.id),
                d.rows.len(),
                cx.processor(move |s, range: std::ops::Range<usize>, _, c| {
                    range
                        .filter_map(|i| {
                            let d = s.page.doc.as_ref()?;
                            d.rows.get(i)?;
                            Some(s.member_line(d, i, reference, width, c))
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&self.page.member_scroll)
            .flex_1()
            .w_full()
            .into_any_element()
        };
        let fill = d.kind == "set" || self.page.inline.is_some() || self.page.table_only(cx);
        col()
            .overflow_hidden()
            .rounded(px(8.))
            .border_1()
            .border_color(palette::rgb(EDGE))
            .when(reference, |r| {
                r.h(px(32. + 30. * d.rows.len().clamp(1, 3) as f32))
                    .flex_shrink_0()
            })
            .when(!reference && fill, |r| r.flex_1())
            .when(!reference && !fill, |r| r.h(px(158.)).min_h(px(68.)))
            .child(header)
            .child(body)
    }

    fn member_line(
        &self,
        d: &Document,
        i: usize,
        reference: bool,
        width: f32,
        cx: &mut Cx,
    ) -> Stateful<Div> {
        let item = &d.rows[i];
        let has_value = d.kind != "set";
        let selected = !reference && i == self.page.selected;
        let cell = self
            .page
            .inline
            .as_ref()
            .filter(|_| selected && d.kind == "hash");
        let left = if item.field.is_empty() {
            tr("(空)")
        } else {
            &item.field
        };
        let right = if item.text.is_empty() {
            tr("(空字符串)")
        } else {
            &item.text
        };
        row()
            .px_3()
            .gap_3()
            .h(MEMBER_HEIGHT)
            .flex_shrink_0()
            .w_full()
            .id(("member", i))
            .text_size(px(12.))
            .when(selected, |r| r.bg(palette::rgb(SELECT)))
            .when(!reference && self.page.watch.changed_row(i), |r| {
                r.bg(palette::rgb(GREEN).opacity(0.17))
            })
            .when(!reference && cell.is_none(), |r| {
                r.cursor_pointer()
                    .hover(|r| r.bg(palette::rgb(HOVER)))
                    .on_click(cx.listener(move |s, event: &ClickEvent, w, c| {
                        if event.click_count() == 2 && s.page.selected == i {
                            s.edit_hash_cell(i, w, c);
                        } else {
                            s.intent(Intent::SelectRow(i), w, c)
                        }
                        c.notify()
                    }))
            })
            .child(
                mono(preview(left, 100))
                    .w(relative(width))
                    .flex_shrink_0()
                    .truncate()
                    .text_color(palette::rgb(if reference { MUTED } else { BLUE })),
            )
            .when_some(cell, |r, field| {
                r.child(
                    div().flex_1().child(
                        Input::new(field)
                            .font_family(MONO)
                            .readonly(self.pending.is_some() || self.locked)
                            .text_size(px(12.)),
                    ),
                )
            })
            .when(has_value && cell.is_none(), |r| {
                r.child(
                    mono(preview(right, 130))
                        .flex_1()
                        .truncate()
                        .when(reference || item.text.is_empty(), |r| {
                            r.text_color(palette::rgb(MUTED))
                        }),
                )
            })
    }

    pub(super) fn append_view(&self, d: &Document, form: &Append, cx: &mut Cx) -> Div {
        let pending = self.pending.is_some();
        let readonly = pending || self.confirm.is_some();
        let count = form.table.len();
        let header = row()
            .gap_2()
            .h(px(31.))
            .flex_shrink_0()
            .child(label(tr("现有数据")))
            .child(muted(page_caption(d)).truncate())
            .child(spacer())
            .when(d.kind == "list", |r| {
                r.child(
                    segments().children(
                        [
                            (tr("头部插入"), InsertAt::Head),
                            (tr("尾部插入"), InsertAt::Tail),
                        ]
                        .map(|(title, pos)| {
                            segment(title, title, form.position == pos, cx, move |desk, _, _| {
                                if let Some(form) = &mut desk.page.appending {
                                    form.position = pos;
                                }
                            })
                            .h(px(25.))
                            .px_2()
                        }),
                    ),
                )
            })
            .when(d.kind != "list", |r| {
                r.child(muted(tr("只读预览")).text_size(px(11.)))
            });
        let error = form.table.problem(cx);
        let ready = !readonly && !self.locked && self.active.is_some() && error.is_none();
        let (icon, tint, hint) = if self.locked || self.active.is_none() {
            ("lock", AMBER, tr("连接并解锁后可添加").into())
        } else if let Some(problem) = error {
            ("circle-alert", AMBER, problem)
        } else {
            ("shield-check", MUTED, tr("保留原数据和过期时间").into())
        };
        let submit = if ready {
            btn("submit", "", true, cx, |s, _, c| s.submit(Edit::Append, c))
                .h(px(33.))
                .child(glyph("plus", 14., 0xffffff))
                .child(tf!("添加 {count} 项", "Add {count}"))
                .into_any_element()
        } else {
            row()
                .h(px(33.))
                .px_3()
                .rounded(px(6.))
                .bg(palette::rgb(SELECT))
                .flex_shrink_0()
                .child(muted(if pending {
                    tr("添加中…").to_string()
                } else {
                    tf!("添加 {count} 项", "Add {count}")
                }))
                .into_any_element()
        };
        col()
            .flex_1()
            .gap(px(10.))
            .when(readonly, |r| {
                r.capture_any_mouse_down(|_, _, c| c.stop_propagation())
            })
            .child(header)
            .child(self.members(d, true, cx))
            .child(form.table.view(readonly, cx))
            .child(
                row()
                    .h(px(40.))
                    .gap_2()
                    .flex_shrink_0()
                    .child(glyph(icon, 14., tint))
                    .child(
                        muted(hint.clone())
                            .flex_1()
                            .truncate()
                            .text_color(palette::rgb(tint))
                            .id("append-hint")
                            .tooltip(move |w, c| Tooltip::new(hint.clone()).build(w, c)),
                    )
                    .child(
                        btn("cancel-append", tr("取消"), false, cx, |s, w, c| {
                            s.intent(Intent::CancelAppend, w, c)
                        })
                        .h(px(33.)),
                    )
                    .child(submit),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{Document, PageHistory};
    #[test]
    fn stream_range_survives_page_and_refresh() {
        let mut pages = PageHistory::default();
        let first = Document {
            kind: "stream".into(),
            filter: "1-0 91-0".into(),
            mode: super::MemberMode::Range,
            next: Some(50),
            ..Default::default()
        };
        let second = Document {
            filter: "51-0 91-0".into(),
            cursor: 50,
            next: None,
            ..first.clone()
        };
        pages.record(Some(&first), &second);
        pages.record(Some(&second), &second);
        assert_eq!(pages.applied_filter(&second), first.filter);
        assert_eq!(pages.previous(&second), Some((0, first.filter)));
    }

    #[test]
    fn back_tracks_real_cursors_and_restores_filters() {
        let page = |i, next| Document {
            key: b"test".to_vec(),
            kind: "hash".into(),
            cursor: i,
            next,
            filter: "a:*".into(),
            ..Document::default()
        };
        let mut history = PageHistory::default();
        let a = page(0, Some(984));
        let b = page(984, Some(3));
        let c = page(3, None);
        history.record(None, &a);
        history.record(Some(&a), &b);
        history.record(Some(&b), &b);
        assert_eq!(history.previous(&b), Some((0, "a:*".into())));
        history.record(Some(&b), &c);
        assert_eq!(history.previous(&c), Some((984, "a:*".into())));
        history.record(Some(&c), &b);
        assert_eq!(history.previous(&b), Some((0, "a:*".into())));
        history.record(Some(&b), &a);
        assert_eq!(history.previous(&a), None);
        history.record(Some(&a), &b);
        let other = Document {
            key: b"other".to_vec(),
            ..c
        };
        history.record(Some(&b), &other);
        assert_eq!(history.previous(&other), None);
    }
}
