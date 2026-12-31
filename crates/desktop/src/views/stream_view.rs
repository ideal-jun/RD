use super::operations_view::{elapsed, empty, frame, metric, notice, strip, table_header};
use super::*;
use desk_core::i18n::tr;
use desk_core::tf;
use desk_redis_client::StreamPage;

fn wait(ms: u64) -> String {
    if ms < 1000 {
        format!("{ms} ms")
    } else {
        elapsed(Some(ms / 1000))
    }
}
fn line(title: &str, n: usize) -> Div {
    row()
        .h(px(38.))
        .px_3()
        .gap_2()
        .flex_shrink_0()
        .child(label(title))
        .child(badge(n.to_string(), MUTED))
}
fn check(yes: bool) -> impl IntoElement {
    glyph(
        if yes { "square-check" } else { "square" },
        15.,
        if yes { BLUE } else { MUTED },
    )
}

impl Desk {
    pub(super) fn stream_view(&self, body: Div, c: &mut Cx) -> Div {
        let v = &self.consumers;
        let mut body = body.child(
            row()
                .gap_2()
                .flex_shrink_0()
                .child(
                    div().flex_1().min_w_0().child(
                        Input::new(&v.key)
                            .prefix(glyph("layers", 14., BLUE))
                            .cleanable(true)
                            .text_size(px(13.)),
                    ),
                )
                .child(btn(
                    "stream-open",
                    if v.running {
                        tr("读取中…")
                    } else {
                        tr("查询")
                    },
                    true,
                    c,
                    |s, _, c| s.query_stream(c),
                ))
                .when(v.matching(c), |r| {
                    r.child(tool(
                        "refresh-stream",
                        "refresh-cw",
                        tr("刷新当前页"),
                        MUTED,
                        c,
                        |s, _, _| {
                            if let Some(page) = &s.consumers.page {
                                s.load_stream(page.query.clone());
                            }
                        },
                    ))
                    .child(muted(tf!("更新于 {}", "Updated {}", v.updated)))
                }),
        );
        if let Some(e) = &v.error {
            body = body.child(notice(e.clone()));
        }
        if let Some(note) = &v.result {
            body = body.child(muted(note.clone()).text_color(palette::rgb(GREEN)));
        }
        let Some(page) = &v.page else {
            return body.child(frame().flex_1().child(if v.running {
                empty("refresh-cw", tr("正在读取消费组"), "")
            } else {
                empty(
                    "layers",
                    tr("查看 Stream 消费情况"),
                    tr("输入完整 Key，或从数据浏览的 Stream 详情进入消费管理"),
                )
            }));
        };
        if !v.matching(c) {
            return body.child(frame().flex_1().child(empty(
                "search",
                tr("等待查询"),
                tr("按 Enter 查询当前 Key"),
            )));
        }
        let Some(group) = page.selected() else {
            return body.child(frame().flex_1().child(empty(
                "users-round",
                tr("此 Stream 还没有消费组"),
                tr("可在数据浏览的 Stream 详情中创建消费组"),
            )));
        };
        body.child(
            strip()
                .child(metric(tr("消费者"), group.consumers.to_string(), BLUE))
                .child(divider())
                .child(metric(
                    tr("待确认 · Pending"),
                    group.pending.to_string(),
                    AMBER,
                ))
                .child(divider())
                .child(metric(
                    tr("未投递 · Lag"),
                    group.lag.map_or("—".to_string(), |n| n.to_string()),
                    GREEN,
                ))
                .child(divider())
                .child(
                    metric(tr("最后投递 ID"), group.last_id.clone(), FG)
                        .flex_1()
                        .min_w(px(224.)),
                ),
        )
        .child(
            row()
                .flex_1()
                .min_h_0()
                .items_stretch()
                .gap_3()
                .child(self.group_list(page, c))
                .child(self.pending_table(page, c)),
        )
    }
    fn group_list(&self, page: &StreamPage, c: &mut Cx) -> Div {
        let groups = uniform_list(
            "stream-groups",
            page.groups.len(),
            c.processor(|s, range: std::ops::Range<usize>, _, c| {
                range
                    .filter_map(|i| {
                        let p = s.consumers.page.as_ref()?;
                        let g = p.groups.get(i)?;
                        let name = display_key(&g.name);
                        let selected = p.query.group.as_ref() == Some(&g.name);
                        Some(
                            clickable(format!("stream-group-{i}"), c, move |s, _, _| {
                                if let Some(p) = &s.consumers.page
                                    && let Some(g) = p.groups.get(i)
                                {
                                    let mut q = p.query.clone();
                                    q.group = Some(g.name.clone());
                                    q.start = None;
                                    q.consumer = None;
                                    s.load_stream(q);
                                }
                            })
                            .px_3()
                            .gap_2()
                            .w_full()
                            .h(px(34.))
                            .when(selected, |r| r.bg(palette::rgb(SELECT)))
                            .when(!selected, |r| r.hover(|r| r.bg(palette::rgb(HOVER))))
                            .child(glyph(
                                "users-round",
                                14.,
                                if selected { BLUE } else { MUTED },
                            ))
                            .child(mono(name.clone()).text_size(px(12.)).flex_1().truncate())
                            .child(badge(g.pending.to_string(), AMBER))
                            .tooltip(move |w, c| Tooltip::new(name.clone()).build(w, c)),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .w_full()
        .flex_1();
        let consumers = uniform_list(
            "stream-consumers",
            page.consumers.len(),
            c.processor(|s, range: std::ops::Range<usize>, _, c| {
                range
                    .filter_map(|i| {
                        let p = s.consumers.page.as_ref()?;
                        let member = p.consumers.get(i)?;
                        let name = display_key(&member.name);
                        let selected = p.query.consumer.as_ref() == Some(&member.name);
                        let mut desc = tf!("空闲 {}", "Idle {}", wait(member.idle_ms));
                        if let Some(ms) = member.inactive_ms {
                            desc.push_str(&tf!(" · 未活跃 {}", " · Inactive {}", wait(ms)));
                        }
                        let tip = format!("{name}\n{desc}");
                        Some(
                            clickable(format!("stream-worker-{i}"), c, move |s, _, _| {
                                if let Some(p) = &s.consumers.page
                                    && let Some(worker) = p.consumers.get(i)
                                {
                                    let mut q = p.query.clone();
                                    q.consumer = (!selected).then(|| worker.name.clone());
                                    q.start = None;
                                    s.load_stream(q);
                                }
                            })
                            .px_3()
                            .gap_2()
                            .w_full()
                            .h(px(51.))
                            .when(selected, |r| r.bg(palette::rgb(SELECT)))
                            .when(!selected, |r| r.hover(|r| r.bg(palette::rgb(HOVER))))
                            .child(
                                col()
                                    .flex_1()
                                    .gap_1()
                                    .child(mono(name).text_size(px(12.)).truncate())
                                    .child(muted(desc).text_size(px(11.)).truncate()),
                            )
                            .child(badge(
                                member.pending.to_string(),
                                if member.pending > 0 { AMBER } else { MUTED },
                            ))
                            .tooltip(move |w, c| Tooltip::new(tip.clone()).build(w, c)),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .w_full()
        .flex_1();
        col()
            .w(px(245.))
            .gap_3()
            .flex_shrink_0()
            .child(
                frame()
                    .h(relative(0.39))
                    .child(line(tr("消费组"), page.groups.len()))
                    .child(groups),
            )
            .child(
                frame()
                    .flex_1()
                    .child(
                        line(tr("消费者"), page.consumers.len())
                            .child(spacer())
                            .child(
                                clickable("consumers-all", c, |s, _, _| {
                                    if let Some(p) = &s.consumers.page {
                                        let mut q = p.query.clone();
                                        q.consumer = None;
                                        q.start = None;
                                        s.load_stream(q);
                                    }
                                })
                                .text_color(palette::rgb(BLUE))
                                .text_size(px(12.))
                                .child(tr("全部")),
                            ),
                    )
                    .when(page.consumers.is_empty(), |el| {
                        el.child(muted(tr("尚无消费者")).p_3())
                    })
                    .child(consumers),
            )
    }
    fn pending_table(&self, page: &StreamPage, c: &mut Cx) -> Div {
        let v = &self.consumers;
        let n = v.selected.len();
        let all = n > 0 && n == page.entries.len();
        let group = page
            .query
            .group
            .as_deref()
            .map(display_key)
            .unwrap_or_default();
        let info = if let Some(owner) = &page.query.consumer {
            format!("{group}  /  {}", display_key(owner))
        } else {
            group
        };
        let mut panel = frame()
            .flex_1()
            .child(
                row()
                    .h(px(46.))
                    .gap_2()
                    .px_3()
                    .flex_shrink_0()
                    .child(label(tr("待确认消息")))
                    .child(muted(info).flex_1().truncate())
                    .when(!v.back.is_empty(), |r| {
                        r.child(
                            btn("pending-prev", tr("上一页"), false, c, |s, _, _| {
                                if let Some(q) = s.consumers.page.as_ref().map(|p| p.query.clone())
                                    && let Some(start) = s.consumers.back.last().cloned()
                                {
                                    s.load_stream(desk_redis_client::StreamQuery { start, ..q });
                                }
                            })
                            .px_2(),
                        )
                    })
                    .child(muted(tf!("第 {} 页", "Page {}", v.back.len() + 1)))
                    .when(page.next.is_some(), |r| {
                        r.child(
                            btn("pending-next", tr("下一页"), false, c, |s, _, _| {
                                if let Some(p) = &s.consumers.page {
                                    let mut q = p.query.clone();
                                    q.start = p.next.clone();
                                    s.load_stream(q);
                                }
                            })
                            .px_2(),
                        )
                    }),
            )
            .child(
                table_header()
                    .gap_2()
                    .child(
                        clickable("check-all", c, move |s, _, _| {
                            let v = &mut s.consumers;
                            if v.running {
                                return;
                            }
                            if let Some(p) = &v.page {
                                v.selected.clear();
                                if !all {
                                    v.selected.extend(0..p.entries.len());
                                }
                            }
                        })
                        .gap_2()
                        .w(px(198.))
                        .child(check(all))
                        .child(muted(tr("消息 ID"))),
                    )
                    .child(muted(tr("当前消费者")).flex_1())
                    .child(muted(tr("空闲时间")).w(px(88.)))
                    .child(muted(tr("投递次数")).w(px(64.)))
                    .child(muted(tr("内容")).w(px(32.))),
            );
        if page.entries.is_empty() {
            panel = panel.child(empty(
                "check-check",
                tr("暂无待确认消息"),
                tr("可刷新查看最新投递情况"),
            ));
        } else {
            panel = panel.child(
                uniform_list(
                    "pending-list",
                    page.entries.len(),
                    c.processor(|s, range: std::ops::Range<usize>, _, c| {
                        range
                            .filter_map(|i| {
                                let v = &s.consumers;
                                let entry = v.page.as_ref()?.entries.get(i)?;
                                let on = v.selected.contains(&i);
                                let owner = display_key(&entry.owner);
                                Some(
                                    row()
                                        .w_full()
                                        .h(px(36.))
                                        .px_3()
                                        .gap_2()
                                        .border_b_1()
                                        .border_color(palette::rgb(EDGE))
                                        .when(on, |r| r.bg(palette::rgb(SELECT)))
                                        .when(!on, |r| r.hover(|r| r.bg(palette::rgb(HOVER))))
                                        .child(
                                            clickable(format!("pending-{i}"), c, move |s, _, _| {
                                                if !s.consumers.running {
                                                    s.consumers.select(i);
                                                }
                                            })
                                            .flex_1()
                                            .gap_2()
                                            .h_full()
                                            .child(
                                                row().gap_2().w(px(198.)).child(check(on)).child(
                                                    mono(entry.id.clone())
                                                        .text_size(px(12.))
                                                        .truncate(),
                                                ),
                                            )
                                            .child(
                                                mono(owner.clone())
                                                    .text_size(px(12.))
                                                    .flex_1()
                                                    .truncate(),
                                            )
                                            .child(muted(wait(entry.idle_ms)).w(px(88.)))
                                            .child(muted(entry.deliveries.to_string()).w(px(64.)))
                                            .tooltip(
                                                move |w, c| Tooltip::new(owner.clone()).build(w, c),
                                            ),
                                        )
                                        .child(
                                            tool(
                                                "entry-view",
                                                "file-text",
                                                tr("只读查看消息"),
                                                BLUE,
                                                c,
                                                move |s, _, _| s.entry_detail(i),
                                            )
                                            .w(px(32.)),
                                        )
                                        .id(("stream-pending", i)),
                                )
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&v.scroll)
                .flex_1()
                .w_full(),
            );
        }
        if let Some(id) = &v.detail {
            panel = panel.child(
                col()
                    .h(relative(0.39))
                    .border_t_1()
                    .border_color(palette::rgb(EDGE))
                    .child(
                        row()
                            .px_3()
                            .gap_2()
                            .child(badge(tr("只读"), GREEN))
                            .child(mono(id.clone()))
                            .child(spacer())
                            .child(tool(
                                "close-entry",
                                "x",
                                tr("关闭预览"),
                                MUTED,
                                c,
                                |s, _, _| s.consumers.detail = None,
                            )),
                    )
                    .child(messages_view::detail_editor(&v.viewer)),
            );
        }
        let unavailable = n == 0 || self.locked || v.running;
        panel.child(
            row()
                .h(px(56.))
                .px_3()
                .gap_2()
                .border_t_1()
                .border_color(palette::rgb(EDGE))
                .flex_shrink_0()
                .child(muted(tf!("已选 {n} 条", "{n} selected")))
                .child(
                    btn("ack", tr("确认消息"), false, c, |s, w, c| {
                        s.review_stream(false, w, c)
                    })
                    .px_2()
                    .when(unavailable, |r| r.opacity(0.5)),
                )
                .child(divider())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(Input::new(&v.target).text_size(px(12.))),
                )
                .child(muted(tr("最小空闲")))
                .child(
                    div().w(px(80.)).child(
                        Input::new(&v.seconds)
                            .suffix(muted(tr("秒")))
                            .text_size(px(12.)),
                    ),
                )
                .child(
                    btn("reassign", tr("重新分配"), true, c, |s, w, c| {
                        s.review_stream(true, w, c)
                    })
                    .px_2()
                    .when(unavailable, |r| r.opacity(0.5)),
                ),
        )
    }
}
