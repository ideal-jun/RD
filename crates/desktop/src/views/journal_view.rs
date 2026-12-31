use super::operations_view::{bytes, empty, frame, notice, table_header};
use super::*;
use crate::journal::Filter;
use desk_core::i18n::tr;
use desk_core::tf;
use desk_redis_client::ImageInfo;
use desk_storage::WriteState;

fn stamp(ms: i64, fmt: &str) -> String {
    chrono::DateTime::from_timestamp_millis(ms)
        .map(|t| t.with_timezone(&chrono::Local).format(fmt).to_string())
        .unwrap_or_else(|| ms.to_string())
}
fn outcome(state: WriteState) -> Div {
    let color = match state {
        WriteState::Success => GREEN,
        WriteState::Failed => RED,
        WriteState::Unknown | WriteState::Partial => AMBER,
    };
    badge(state.label(), color).text_size(px(11.))
}
fn deadline(ms: i64) -> String {
    match ms {
        -2 => tr("不存在").into(),
        -1 => tr("永久").into(),
        _ => stamp(ms, "%Y-%m-%d %H:%M:%S%.3f"),
    }
}
fn image_row(title: &str, info: Option<ImageInfo>) -> Div {
    let size = info
        .filter(|i| i.expires != -2)
        .map_or_else(|| "—".to_string(), |i| bytes(i.bytes as u64));
    let ttl = info.map_or_else(|| tr("未收到回执").to_string(), |i| deadline(i.expires));
    row()
        .h(px(33.))
        .px_2()
        .gap_1()
        .flex_shrink_0()
        .child(muted(title).w(px(56.)))
        .child(mono(size).w(px(76.)).text_size(px(11.)))
        .child(mono(ttl).flex_1().text_size(px(11.)).truncate())
}
fn comparison(title: &str, result: Option<bool>) -> Div {
    let (label, color) = match result {
        Some(true) => (tr("一致"), GREEN),
        Some(false) => (tr("不同"), RED),
        None => (tr("未知"), AMBER),
    };
    badge(format!("{title} {label}"), color).text_size(px(11.))
}
impl Desk {
    pub(super) fn dock_history(&self, c: &mut Cx) -> Div {
        let j = &self.journal;
        let mut body = col().id("dock-history").overflow_y_scroll().flex_1();
        if let Some(error) = &j.error {
            body = body.child(notice(error.clone()));
        }
        if let Some(data) = &j.data {
            for record in &data.rows {
                let r = &record.receipt;
                let id = r.id;
                body = body.child(
                    clickable(format!("dock-receipt-{id}"), c, move |s, w, c| {
                        if !s.journal.pending {
                            s.tab = Tab::Journal;
                            s.journal.filter = Filter::All;
                            set(&s.journal.query, "", w, c);
                            s.journal.filter_rows(c);
                            s.journal.select(Some(id));
                            w.focus(&s.focus, c);
                        }
                    })
                    .h(px(32.))
                    .flex_shrink_0()
                    .px_3()
                    .gap_3()
                    .hover(|r| r.bg(palette::rgb(HOVER)))
                    .child(muted(stamp(r.at, "%m-%d %H:%M:%S")))
                    .child(label(r.operation.clone()))
                    .child(mono(r.scope.clone()).flex_1().truncate())
                    .child(outcome(r.state)),
                );
            }
        }
        if j.error.is_none() && j.data.as_ref().is_none_or(|h| h.rows.is_empty()) {
            body = body.child(
                muted(if j.pending {
                    tr("正在读取记录")
                } else {
                    tr("还没有写入记录")
                })
                .p_3(),
            );
        }
        col().flex_1().child(body)
    }
    pub(super) fn journal_view(&self, c: &mut Cx) -> Div {
        let j = &self.journal;
        let data = j.data.as_ref();
        let total = data.map_or(0, |d| d.rows.len());
        let mut body = col().size_full().p(px(19.)).gap_3().child(
            row()
                .flex_shrink_0()
                .gap_2()
                .child(heading(tr("操作记录")))
                .child(badge(
                    format!("DB {}", self.active.as_ref().map_or(0, |p| p.db)),
                    BLUE,
                ))
                .child(muted(tf!(
                    "{} / {total} 条",
                    "{} / {total} entries",
                    j.visible.len()
                )))
                .child(spacer())
                .child(
                    muted(if data.is_some_and(|h| h.persistent) {
                        tr("本机保留近 30 天 · 每库最多 200 条")
                    } else {
                        tr("临时连接 · 记录仅在当前会话保留")
                    })
                    .truncate(),
                )
                .child(tool(
                    "journal-refresh",
                    "refresh-cw",
                    tr("刷新操作记录"),
                    MUTED,
                    c,
                    |s, _, _| s.load_history(),
                ))
                .child(tool(
                    "journal-clear",
                    "trash",
                    tr("清空当前 DB 的操作记录和快照"),
                    MUTED,
                    c,
                    |s, w, c| {
                        if !s.journal.pending
                            && s.journal.data.as_ref().is_some_and(|d| !d.rows.is_empty())
                        {
                            s.confirm = Some(Confirm::ClearReceipts);
                            w.focus(&s.focus, c);
                        }
                    },
                )),
        );
        let mut filters = segments();
        for (index, title, f) in [
            (0, tr("全部"), Filter::All),
            (1, tr("有快照"), Filter::Recover),
            (2, tr("结果未知"), Filter::Unknown),
            (3, tr("失败或部分完成"), Filter::Issues),
        ] {
            let on = f == j.filter;
            filters = filters.child(
                clickable(format!("journal-filter-{index}"), c, move |s, _, c| {
                    s.journal.filter = f;
                    s.journal.filter_rows(c);
                })
                .h(px(28.))
                .px_3()
                .rounded_md()
                .when(on, |r| r.bg(palette::rgb(SELECT)))
                .when(!on, |r| r.hover(|h| h.bg(palette::rgb(HOVER))))
                .child(
                    label(title)
                        .text_size(px(12.))
                        .text_color(palette::rgb(if on { BLUE } else { MUTED })),
                ),
            );
        }
        body = body.child(
            row()
                .gap_3()
                .flex_shrink_0()
                .child(filters)
                .child(spacer())
                .child(
                    div().w(px(280.)).child(
                        Input::new(&j.query)
                            .cleanable(true)
                            .prefix(glyph("search", 14., MUTED))
                            .text_size(px(12.)),
                    ),
                ),
        );
        if data.is_some_and(|d| d.degraded) {
            body = body.child(notice(
                tr("本机操作记录读写异常，部分摘要可能仅在当前会话可用").into(),
            ));
        }
        if let Some(e) = &j.error {
            body = body.child(notice(e.clone()));
        }
        if let Some(t) = &j.note {
            body = body.child(muted(t.clone()).truncate().text_color(palette::rgb(GREEN)));
        }
        if j.visible.is_empty() {
            return body.child(frame().flex_1().child(if j.pending {
                empty("refresh-cw", tr("正在读取记录"), "")
            } else if total == 0 {
                empty(
                    "rotate-ccw-clock",
                    tr("还没有写入记录"),
                    tr("在当前 DB 编辑或删除 Key 后，可以在这里核对结果"),
                )
            } else {
                empty(
                    "search",
                    tr("没有匹配的操作"),
                    tr("请更换筛选条件或搜索内容"),
                )
            }));
        }
        let list = uniform_list(
            "journal-list",
            j.visible.len(),
            c.processor(|s, range: std::ops::Range<usize>, _, c| {
                let j = &s.journal;
                range
                    .filter_map(|i| {
                        let record = j.data.as_ref()?.rows.get(*j.visible.get(i)?)?;
                        let r = &record.receipt;
                        let id = r.id;
                        let selected = j.selected == Some(id);
                        let scope = r.scope.clone();
                        Some(
                            clickable(format!("receipt-{id}"), c, move |s, _, _| {
                                if !s.journal.pending {
                                    s.journal.select(Some(id));
                                }
                            })
                            .w_full()
                            .h(px(53.))
                            .px_3()
                            .gap_2()
                            .border_b_1()
                            .border_color(palette::rgb(EDGE))
                            .when(selected, |r| r.bg(palette::rgb(SELECT)))
                            .when(!selected, |r| r.hover(|r| r.bg(palette::rgb(HOVER))))
                            .child(
                                col()
                                    .w(px(78.))
                                    .gap(px(2.))
                                    .flex_shrink_0()
                                    .child(mono(stamp(r.at, "%H:%M:%S")).text_size(px(12.)))
                                    .child(muted(stamp(r.at, "%m-%d")).text_size(px(11.))),
                            )
                            .child(label(r.operation.clone()).w(px(98.)).truncate())
                            .child(
                                mono(scope.clone())
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(px(12.))
                                    .truncate(),
                            )
                            .child(
                                row()
                                    .w(px(20.))
                                    .when(record.available && j.remaining(record) > 0, |r| {
                                        r.child(glyph("shield-check", 14., GREEN))
                                    }),
                            )
                            .child(row().w(px(76.)).child(outcome(r.state)))
                            .tooltip(move |w, c| Tooltip::new(scope.clone()).build(w, c)),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&j.scroll)
        .flex_1()
        .w_full();
        let table = frame()
            .flex_1()
            .child(
                table_header()
                    .gap_2()
                    .child(muted(tr("时间")).w(px(78.)))
                    .child(muted(tr("操作")).w(px(98.)))
                    .child(muted(tr("Key / 影响范围")).flex_1())
                    .child(muted(tr("结果")).w(px(76.))),
            )
            .child(list);
        body.child(
            row()
                .flex_1()
                .min_h_0()
                .gap_3()
                .items_stretch()
                .child(table)
                .child(self.record_panel(c)),
        )
        .child(
            muted(tr(
                "快照仅在内存中保留，最长 30 分钟。核对只读取 Redis，不会重试写入。",
            ))
            .text_size(px(11.))
            .truncate(),
        )
    }
    fn record_panel(&self, c: &mut Cx) -> Div {
        let j = &self.journal;
        let mut panel = frame()
            .w(px(if self.widths.compact(c) { 360. } else { 408. }))
            .flex_shrink_0();
        let Some(row_data) = j.selected.and_then(|id| j.row(id)) else {
            return panel;
        };
        let r = &row_data.receipt;
        let id = r.id;
        let mut details = col()
            .id("receipt-details")
            .flex_1()
            .overflow_y_scroll()
            .gap_3()
            .p_4()
            .child(
                row()
                    .gap_2()
                    .child(label(r.operation.clone()))
                    .child(outcome(r.state))
                    .child(spacer())
                    .child(muted(stamp(r.at, "%m-%d %H:%M:%S"))),
            )
            .child(
                mono(r.scope.clone())
                    .text_size(px(14.))
                    .text_color(palette::rgb(BLUE)),
            )
            .child(
                muted(format!(
                    "{}   /   DB {}",
                    self.active.as_ref().map_or("", |p| p.name.as_str()),
                    r.db
                ))
                .truncate(),
            )
            .child(muted(r.outcome.clone()));
        let available = row_data.available && j.remaining(row_data) > 0;
        if available && let Some((before, after)) = row_data.images {
            let mut states = col()
                .flex_shrink_0()
                .bg(palette::rgb(CODE))
                .rounded_md()
                .py_1()
                .child(
                    row()
                        .h(px(29.))
                        .px_2()
                        .gap_1()
                        .child(muted(tr("状态")).w(px(56.)))
                        .child(muted(tr("快照大小")).w(px(76.)))
                        .child(muted(tr("过期时间"))),
                )
                .child(image_row(tr("写入前"), Some(before)))
                .child(image_row(tr("写入后"), after));
            if let Some(v) = &j.check {
                states = states.child(image_row(tr("当前"), Some(v.current)));
            }
            details = details.child(states);
            if let Some(v) = &j.check {
                details = details
                    .child(
                        row()
                            .gap_2()
                            .child(comparison(
                                if v.field_check {
                                    tr("目标字段")
                                } else {
                                    tr("内容")
                                },
                                v.value_matches,
                            ))
                            .child(comparison(tr("过期时间"), v.expiry_matches)),
                    )
                    .child(muted(v.explanation));
                if let Some(items) = &v.previews {
                    details = details.child(
                        clickable("show-receipt-text", c, |s, _, _| {
                            s.journal.show_text = !s.journal.show_text
                        })
                        .gap_1()
                        .child(glyph(
                            if j.show_text {
                                "chevron-down"
                            } else {
                                "chevron-right"
                            },
                            13.,
                            BLUE,
                        ))
                        .child(
                            muted(if j.show_text {
                                tr("收起值预览")
                            } else {
                                tr("查看值预览")
                            })
                            .text_color(palette::rgb(BLUE)),
                        ),
                    );
                    if j.show_text {
                        for (label, text) in
                            [tr("写入前"), tr("预期值"), tr("当前值")].iter().zip(items)
                        {
                            details = details.child(
                                row()
                                    .gap_2()
                                    .child(muted(*label).w(px(48.)).flex_shrink_0())
                                    .child(mono(text.clone()).text_size(px(12.)).flex_1()),
                            );
                        }
                    }
                }
            } else {
                details = details.child(muted(if !row_data.restorable {
                    tr("可以只读核对当前状态。此记录不支持恢复。")
                } else {
                    tr("核对内容和过期时间。若有后续改动，将禁止恢复。")
                }));
            }
            details = details.child(row().gap_1().child(glyph("clock-3", 13., MUTED)).child(
                muted(tf!(
                    "快照剩余约 {} 分钟",
                    "About {} min left",
                    j.remaining(row_data).div_ceil(60)
                )),
            ));
        } else {
            let note = if !row_data.reason.is_empty() {
                row_data.reason.as_str()
            } else if row_data.available {
                tr("快照已超时")
            } else {
                tr("此操作仅保留摘要，无法自动核对或恢复")
            };
            details = details.child(
                col()
                    .rounded_md()
                    .bg(palette::rgb(CODE))
                    .p_3()
                    .gap_2()
                    .child(label(tr("仅操作摘要")))
                    .child(muted(note)),
            );
        }
        panel = panel.child(details);
        if available {
            let ready = j.check.as_ref().is_some_and(|v| v.can_restore);
            panel = panel.child(
                row()
                    .gap_2()
                    .p_3()
                    .flex_shrink_0()
                    .border_t_1()
                    .border_color(palette::rgb(EDGE))
                    .child(btn(
                        "verify-write",
                        if j.pending {
                            tr("处理中…")
                        } else if j.check.is_some() {
                            tr("重新核对")
                        } else {
                            tr("核对写入结果")
                        },
                        !ready,
                        c,
                        move |s, _, _| s.journal_request(Req::Verify(id)),
                    ))
                    .child(spacer())
                    .when(ready, |el| {
                        el.child(
                            btn(
                                "restore-record",
                                if self.locked {
                                    tr("请先解锁")
                                } else {
                                    tr("恢复到操作前")
                                },
                                true,
                                c,
                                move |s, w, c| s.review_restore(id, w, c),
                            )
                            .when(self.locked, |b| b.opacity(0.5)),
                        )
                    }),
            );
        }
        panel
    }
    pub(super) fn restore_review(&self) -> Option<impl IntoElement> {
        let Some(Confirm::Restore(id)) = &self.confirm else {
            return None;
        };
        let r = &self.journal.row(*id)?.receipt;
        let v = self.journal.check.as_ref()?;
        let action = if v.before.expires == -2 {
            tr("撤销新建将删除当前 Key。")
        } else if v.current.expires == -2 {
            tr("将重新创建该 Key，并保留原过期时间。")
        } else {
            tr("将用操作前的完整快照替换当前 Key。")
        };
        Some(
            col()
                .gap_2()
                .p_3()
                .rounded_md()
                .bg(palette::rgb(CODE))
                .child(label(format!(
                    "{}  ·  {}",
                    stamp(r.at, "%m-%d %H:%M:%S"),
                    r.operation
                )))
                .child(mono(display_key(&v.key)).truncate())
                .child(image_row(tr("当前"), Some(v.current)))
                .child(image_row(tr("恢复后"), Some(v.before)))
                .child(muted(action).text_color(palette::rgb(AMBER))),
        )
    }
}
