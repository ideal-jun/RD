use super::*;
use desk_core::i18n::tr;
use desk_core::tf;

fn tag(p: &Peer) -> Div {
    badge(
        p.category(),
        if p.flags.contains('b') {
            AMBER
        } else if p.protected().is_some() {
            BLUE
        } else {
            GREEN
        },
    )
}
fn text_or<'a>(value: &'a str, fallback: &'a str) -> &'a str {
    if value.is_empty() { fallback } else { value }
}

impl Desk {
    pub(super) fn clients_view(&self, mut body: Div, c: &mut Cx) -> Div {
        let state = &self.ops;
        let rows = &state.peers.rows;
        let count = |flag| rows.iter().filter(|r| r.flags.contains(flag)).count();
        let known = rows.iter().filter_map(|r| r.memory).collect::<Vec<_>>();
        let bytes =
            (!known.is_empty()).then(|| known.iter().copied().fold(0u64, u64::saturating_add));
        let mut top = row()
            .gap_2()
            .flex_shrink_0()
            .child(label(tr("节点全部 DB")))
            .child(muted(if state.refreshed_at.is_empty() {
                "".into()
            } else {
                tf!("{} 更新", "Updated {}", state.refreshed_at)
            }))
            .child(spacer());
        if self.locked {
            top = top.child(badge(tr("生产只读"), AMBER));
        }
        top = top
            .child(
                clickable("auto-clients", c, |s, _, _| s.ops.auto = !s.ops.auto)
                    .gap_1()
                    .child(glyph(
                        if state.auto { "square-check" } else { "square" },
                        14.,
                        if state.auto { BLUE } else { MUTED },
                    ))
                    .child(muted(tr("3 秒刷新"))),
            )
            .child(
                btn("refresh-clients", "", false, c, |s, _, _| {
                    s.ops.client_error.clear();
                    s.fetch_clients();
                })
                .child(glyph("refresh-cw", 14., MUTED))
                .child(if state.fetching {
                    tr("刷新中…")
                } else {
                    tr("刷新")
                }),
            );
        body = body.child(top).child(
            strip()
                .child(metric(tr("客户端"), rows.len().to_string(), FG))
                .child(metric(tr("阻塞"), count('b').to_string(), AMBER))
                .child(metric(tr("发布订阅"), count('P').to_string(), GREEN))
                .child(metric(tr("已知连接内存"), optional(bytes), BLUE)),
        );
        let mut order = segments();
        for (i, name) in ["ID ↓", tr("空闲 ↓"), tr("内存 ↓")].into_iter().enumerate() {
            order = order.child(segment(
                name,
                name,
                state.peer_order == i,
                c,
                move |s, _, c| {
                    s.ops.peer_order = i;
                    s.ops.client_scroll = UniformListScrollHandle::new();
                    s.ops.filter_peers(c);
                },
            ));
        }
        body = body.child(
            row()
                .gap_3()
                .flex_shrink_0()
                .child(
                    div().flex_1().child(
                        Input::new(&state.filter)
                            .cleanable(true)
                            .prefix(glyph("search", 14., MUTED)),
                    ),
                )
                .child(muted(tf!("{} 条", "{} entries", state.visible.len())))
                .child(order),
        );
        if !state.client_error.is_empty() || !state.peers.warnings.is_empty() {
            body = body.child(notice(
                std::iter::once(&state.client_error)
                    .chain(state.peers.warnings.iter())
                    .filter(|s| !s.is_empty())
                    .cloned()
                    .collect::<Vec<_>>()
                    .join(" · "),
            ));
        }
        let mut table = frame().flex_1().child(
            table_header()
                .child(muted(tr("地址 / 来源节点")).text_size(px(11.)).flex_1())
                .child(column(tr("客户端 / 用户"), 112.))
                .child(column(tr("状态"), 65.))
                .child(column("DB", 32.))
                .child(column(tr("最近命令"), 83.))
                .child(column(tr("空闲"), 66.).text_right())
                .child(column(tr("内存"), 90.).text_right()),
        );
        if state.visible.is_empty() {
            table = table.child(empty(
                "users-round",
                if state.fetching {
                    tr("正在刷新…")
                } else {
                    tr("暂无匹配的客户端")
                },
                tr("可输入地址、名称、用户、命令或 DB 编号筛选。"),
            ));
        } else {
            table = table.child(
                uniform_list(
                    ("peer-list", self.uid as usize),
                    state.visible.len(),
                    c.processor(|s, range: std::ops::Range<usize>, _, c| {
                        range.map(|i| s.peer_row(i, c)).collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&state.client_scroll)
                .flex_1()
                .w_full(),
            );
        }
        body = body.child(table);
        if let Some(p) = state.selection() {
            let mut action = row().gap_2().flex_shrink_0();
            if let Some(why) = p.protected().or(self.locked.then_some(tr("生产只读"))) {
                action = action
                    .child(glyph("shield-check", 15., BLUE))
                    .child(muted(why));
            } else if state.closing || state.fetching {
                action = action.child(muted(if state.closing {
                    tr("正在断开…")
                } else {
                    tr("正在核对…")
                }));
            } else {
                action = action.child(
                    btn("close-peer", "", false, c, |s, _, _| s.review_close())
                        .text_color(palette::rgb(RED))
                        .child(glyph("unplug", 14., RED))
                        .child(tr("断开客户端")),
                );
            }
            let addr = p.addr.clone();
            body=body.child(frame().p_3().gap_2().flex_shrink_0()
                .child(row().gap_2().child(label(format!("#{}",p.id)))
                    .child(mono(&p.addr).truncate())
                    .child(tool("copy-address","copy",tr("复制客户端地址"),MUTED,c,move|s,_,c|{
                        c.write_to_clipboard(ClipboardItem::new_string(addr.clone()));s.note(tr("已复制客户端地址"));
                    }))
                    .child(muted(tf!("来自 {}", "From {}",p.node)).truncate().flex_1()).child(action))
                .child(muted(tf!("已连接 {}    ·    标记 {}    ·    订阅 {}    ·    输出缓冲 {}    ·    用户 {}", "Connected {}    ·    Flags {}    ·    Subs {}    ·    Buffer {}    ·    User {}",
                    elapsed(p.age),p.flags,p.subscriptions,optional(p.output),text_or(&p.user,tr("未知")))).truncate()));
        } else {
            body = body.child(
                muted(tr(
                    "选择客户端查看连接详情。断开操作需要确认，应用自身和复制连接受保护。",
                ))
                .text_size(px(11.)),
            );
        }
        body
    }
    fn peer_row(&self, i: usize, c: &mut Cx) -> Stateful<Div> {
        let p = &self.ops.peers.rows[self.ops.visible[i]];
        let id = (p.node.clone(), p.id);
        let on = self.ops.selected.as_ref() == Some(&id);
        let tip = format!("{}  ·  #{}  ·  {}  ·  {}", p.node, p.id, p.addr, p.name);
        clickable(format!("client-row-{i}"), c, move |s, _, _| {
            s.ops.selected = if on { None } else { Some(id.clone()) };
        })
        .w_full()
        .h(px(50.))
        .px_3()
        .gap_2()
        .border_b_1()
        .border_color(palette::rgb(EDGE))
        .when(on, |r| r.bg(palette::rgb(SELECT)))
        .when(!on, |r| r.hover(|r| r.bg(palette::rgb(HOVER))))
        .child(
            col()
                .flex_1()
                .gap(px(2.))
                .child(mono(&p.addr).text_size(px(12.)).truncate())
                .child(muted(&p.node).text_size(px(10.)).truncate()),
        )
        .child(
            col()
                .w(px(112.))
                .gap(px(2.))
                .child(
                    label(format!("#{}  {}", p.id, p.name))
                        .text_size(px(12.))
                        .truncate(),
                )
                .child(muted(text_or(&p.user, "—")).text_size(px(10.)).truncate()),
        )
        .child(row().w(px(65.)).child(tag(p)))
        .child(cell(
            p.db.map_or_else(|| "—".into(), |n| n.to_string()),
            32.,
        ))
        .child(cell(&p.command, 83.))
        .child(cell(elapsed(p.idle), 66.).text_right())
        .child(
            cell(optional(p.memory), 90.)
                .text_right()
                .text_color(palette::rgb(BLUE)),
        )
        .tooltip(move |w, c| Tooltip::new(tip.clone()).build(w, c))
    }
}
