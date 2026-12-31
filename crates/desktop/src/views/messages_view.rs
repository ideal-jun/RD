use super::operations_view::{empty, frame, notice, table_header};
use super::*;
use desk_core::i18n::tr;
use desk_core::tf;
use gpui_kit::component::input::Textarea;

fn chip(text: &str, color: u32) -> Div {
    badge(text, color).text_size(px(11.))
}
pub(super) fn detail_editor(editor: &Entity<EditorState>) -> Div {
    col()
        .flex_1()
        .bg(palette::rgb(CODE))
        .py_2()
        .overflow_hidden()
        .child(
            Editor::new(editor)
                .appearance(false)
                .bordered(false)
                .readonly(true)
                .h(relative(1.))
                .text_size(px(12.))
                .line_height(px(20.)),
        )
}
impl Desk {
    pub(super) fn message_review(&self) -> Option<impl IntoElement> {
        let mut box_ = col()
            .id("message-review")
            .bg(palette::rgb(CODE))
            .max_h(px(210.))
            .rounded_md()
            .p_3()
            .gap_2()
            .overflow_y_scroll();
        match &self.confirm {
            Some(Confirm::Publish(p)) => {
                box_ = box_.child(label(p.channel.clone())).child(
                    mono(if p.body.is_empty() {
                        tr("(空消息)").into()
                    } else {
                        preview(&p.body, 1200)
                    })
                    .text_size(px(12.)),
                );
            }
            Some(Confirm::Settle(m)) => {
                box_ = box_.child(label(format!(
                    "{}  /  {}",
                    display_key(&m.key),
                    display_key(&m.group)
                )));
                if let desk_redis_client::Settlement::Claim { target, .. } = &m.action {
                    box_ = box_.child(muted(tf!("目标消费者  {target}", "Target  {target}")));
                }
                for entry in &m.entries {
                    box_ = box_.child(
                        mono(format!("{}   ·   {}", entry.id, display_key(&entry.owner)))
                            .text_size(px(12.)),
                    );
                }
            }
            _ => return None,
        }
        Some(box_)
    }
    pub(super) fn message_view(&self, c: &mut Cx) -> Div {
        let m = &self.messages;
        let mut tabs = segments();
        for (stream, title, icon) in [
            (false, "Pub/Sub", "radio"),
            (true, tr("Stream 消费"), "layers"),
        ] {
            let selected = stream == m.stream;
            let color = if selected { BLUE } else { MUTED };
            tabs = tabs.child(
                clickable(title, c, move |s, w, c| {
                    s.messages.stream = stream;
                    w.focus(&s.focus, c);
                })
                .h(px(29.))
                .gap_2()
                .px_3()
                .rounded_md()
                .when(selected, |r| r.bg(palette::rgb(SELECT)))
                .when(!selected, |r| r.hover(|r| r.bg(palette::rgb(HOVER))))
                .child(glyph(icon, 14., color))
                .child(
                    label(title)
                        .text_color(palette::rgb(color))
                        .text_size(px(12.)),
                ),
            );
        }
        let body = col().size_full().p(px(19.)).gap_3().child(
            row()
                .flex_shrink_0()
                .gap_3()
                .child(heading(tr("消息调试")))
                .child(tabs)
                .child(spacer())
                .child(
                    muted(if m.stream {
                        tr("消费组和待确认消息仅属于当前 DB")
                    } else {
                        tr("频道在同一实例的所有 DB 之间共享")
                    })
                    .truncate(),
                ),
        );
        if m.stream {
            return self.stream_view(body, c);
        }
        body.child(
            row()
                .items_stretch()
                .flex_1()
                .min_h_0()
                .gap_3()
                .child(self.channel_panel(c))
                .child(self.feed_panel(c)),
        )
    }
    fn channel_panel(&self, c: &mut Cx) -> Div {
        let m = &self.messages;
        let mut topics = col()
            .id("subscribed-topics")
            .flex_1()
            .min_h(px(48.))
            .gap_1()
            .overflow_y_scroll();
        if let Some(sub) = &m.subscription {
            for (i, t) in sub.topics.iter().enumerate() {
                let name = t.name.clone();
                let title = name.clone();
                let topic = t.clone();
                let pattern = t.pattern;
                topics = topics.child(
                    row()
                        .gap_1()
                        .h(px(32.))
                        .flex_shrink_0()
                        .child(
                            clickable(format!("use-topic-{i}"), c, move |s, w, c| {
                                set(&s.messages.topic, name.clone(), w, c);
                                s.messages.pattern = pattern;
                                if !pattern {
                                    set(&s.messages.publish_to, name.clone(), w, c);
                                }
                            })
                            .flex_1()
                            .min_w_0()
                            .gap_2()
                            .h_full()
                            .rounded_md()
                            .px_1()
                            .hover(|r| r.bg(palette::rgb(HOVER)))
                            .child(dot(if pattern { AMBER } else { GREEN }))
                            .child(mono(t.name.clone()).truncate().flex_1().text_size(px(12.)))
                            .when(pattern, |r| r.child(chip(tr("模式"), AMBER)))
                            .tooltip(move |w, c| Tooltip::new(title.clone()).build(w, c)),
                        )
                        .child(tool(
                            "remove-topic",
                            "x",
                            tr("取消订阅"),
                            MUTED,
                            c,
                            move |s, _, _| s.listen(topic.clone(), false),
                        ))
                        .id(("topic-row", i)),
                );
            }
        } else {
            topics = topics.child(
                muted(tr("可同时订阅多个频道和模式"))
                    .py_2()
                    .text_size(px(11.)),
            );
        }
        let count = m.subscription.as_ref().map_or(0, |s| s.topics.len());
        let top = frame()
            .p_3()
            .gap_2()
            .flex_1()
            .child(
                row()
                    .gap_2()
                    .child(label(tr("订阅")))
                    .child(chip(
                        &count.to_string(),
                        if count > 0 { GREEN } else { MUTED },
                    ))
                    .child(spacer())
                    .child(
                        segments()
                            .child(segment("topic", tr("频道"), !m.pattern, c, |s, _, _| {
                                s.messages.pattern = false
                            }))
                            .child(segment("pattern", tr("模式"), m.pattern, c, |s, _, _| {
                                s.messages.pattern = true
                            })),
                    ),
            )
            .child(
                row()
                    .gap_2()
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .child(Input::new(&m.topic).text_size(px(12.))),
                    )
                    .child(
                        btn("listen", tr("订阅"), true, c, |s, w, c| {
                            s.subscribe_topic(w, c)
                        })
                        .px_2()
                        .when(m.pending, |el| el.opacity(0.55)),
                    ),
            )
            .child(
                muted(if m.pattern {
                    tr("例如 orders:*，匹配多个频道")
                } else {
                    tr("精确匹配，例如 orders:new")
                })
                .text_size(px(11.)),
            )
            .child(topics);
        let publish = frame()
            .p_3()
            .gap_2()
            .flex_shrink_0()
            .child(
                row()
                    .child(label(tr("发布消息")))
                    .child(spacer())
                    .when(self.locked, |r| r.child(chip(tr("只读"), AMBER))),
            )
            .child(Input::new(&m.publish_to).text_size(px(12.)))
            .child(
                Textarea::new(&m.body)
                    .aria_label(tr("发布内容"))
                    .text_size(px(12.))
                    .line_height(px(18.)),
            )
            .child(
                row()
                    .gap_2()
                    .child(
                        muted(m.receipt.clone().unwrap_or_default())
                            .flex_1()
                            .truncate()
                            .text_size(px(11.))
                            .text_color(palette::rgb(GREEN)),
                    )
                    .child(
                        btn("publish", tr("发布"), true, c, |s, w, c| {
                            s.review_publish(w, c)
                        })
                        .child(glyph("send", 13., 0xffffff))
                        .when(self.locked || m.pending, |el| el.opacity(0.5)),
                    ),
            );
        col()
            .w(px(if self.widths.compact(c) { 268. } else { 306. }))
            .flex_shrink_0()
            .gap_3()
            .child(top)
            .child(publish)
    }
    fn feed_panel(&self, c: &mut Cx) -> Div {
        let m = &self.messages;
        let active = m.subscription.is_some();
        let status = if m.paused {
            tf!("暂停 · +{}", "Paused · +{}", m.waiting)
        } else if active {
            tr("接收中").into()
        } else {
            tr("未订阅").into()
        };
        let mut inbox = frame()
            .flex_1()
            .child(
                row()
                    .h(px(52.))
                    .px_3()
                    .gap_2()
                    .flex_shrink_0()
                    .child(chip(
                        &status,
                        if m.paused {
                            AMBER
                        } else if active {
                            GREEN
                        } else {
                            MUTED
                        },
                    ))
                    .child(muted(format!("{} / {}", m.visible.len(), m.seen)))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&m.filter)
                                .cleanable(true)
                                .prefix(glyph("search", 13., MUTED))
                                .text_size(px(12.)),
                        ),
                    )
                    .child(
                        btn(
                            "pause",
                            if m.paused { tr("继续") } else { tr("暂停") },
                            false,
                            c,
                            |s, _, _| {
                                if s.messages.subscription.is_some() {
                                    s.messages.paused = !s.messages.paused;
                                }
                            },
                        )
                        .px_2()
                        .child(glyph(if m.paused { "play" } else { "pause" }, 13., BLUE))
                        .when(!active, |el| el.opacity(0.45)),
                    )
                    .child(tool(
                        "clear-packets",
                        "trash",
                        tr("清空消息记录"),
                        MUTED,
                        c,
                        |s, w, c| s.messages.clear(w, c),
                    )),
            )
            .child(
                table_header()
                    .gap_3()
                    .child(muted(tr("接收时间")).w(px(103.)))
                    .child(muted(tr("频道")).w(relative(0.27)))
                    .child(muted(tr("消息内容")))
                    .child(spacer())
                    .child(muted(tr("大小"))),
            );
        if m.visible.is_empty() {
            inbox = inbox.child(if !m.history.is_empty() {
                empty(
                    "list-filter",
                    tr("没有匹配的消息"),
                    tr("试试其他关键词或清除筛选"),
                )
            } else if active {
                empty(
                    "radio",
                    tr("等待消息"),
                    tr("可在左侧发布消息，或从其他客户端发送"),
                )
            } else {
                empty(
                    "inbox",
                    tr("尚未订阅"),
                    tr("在左侧输入频道名称，或切换到模式订阅"),
                )
            });
        } else {
            inbox = inbox.child(
                uniform_list(
                    ("packets", self.uid as usize),
                    m.visible.len(),
                    c.processor(|s, range: std::ops::Range<usize>, _, c| {
                        range
                            .filter_map(|i| {
                                let m = &s.messages;
                                let msg = m.history.get(*m.visible.get(i)?)?;
                                let id = msg.id;
                                let selected = m.selected == Some(id);
                                let text = if msg.text.is_empty() {
                                    tr("(空消息)").into()
                                } else {
                                    preview(&msg.text, 140)
                                };
                                Some(
                                    clickable(format!("message-{id}"), c, move |s, w, c| {
                                        s.messages.select(id, true, w, c)
                                    })
                                    .w_full()
                                    .h(px(35.))
                                    .px_3()
                                    .gap_3()
                                    .border_b_1()
                                    .border_color(palette::rgb(EDGE))
                                    .when(selected, |r| r.bg(palette::rgb(SELECT)))
                                    .when(!selected, |r| r.hover(|r| r.bg(palette::rgb(HOVER))))
                                    .child(
                                        mono(msg.time.clone())
                                            .w(px(103.))
                                            .text_size(px(12.))
                                            .text_color(palette::rgb(MUTED)),
                                    )
                                    .child(
                                        mono(preview(&msg.channel, 130))
                                            .w(relative(0.27))
                                            .text_size(px(12.))
                                            .text_color(palette::rgb(if msg.pattern.is_some() {
                                                AMBER
                                            } else {
                                                BLUE
                                            }))
                                            .truncate(),
                                    )
                                    .child(mono(text).text_size(px(12.)).flex_1().truncate())
                                    .child(
                                        muted(operations_view::bytes(msg.bytes as u64))
                                            .text_size(px(11.)),
                                    ),
                                )
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .track_scroll(&m.scroll)
                .flex_1()
                .w_full(),
            );
        }
        let mut right = col().flex_1().gap_3();
        if let Some(e) = &m.error {
            right = right.child(notice(e.clone()));
        }
        if m.dropped > 0 {
            right = right.child(notice(tf!(
                "缓冲已满，累计跳过 {} 条消息",
                "Buffer full. Skipped {} messages",
                m.dropped
            )));
        }
        right = right.child(inbox);
        if let Some(msg) = m.current() {
            let mut header = row()
                .flex_shrink_0()
                .h(px(43.))
                .gap_2()
                .px_3()
                .child(label(preview(&msg.channel, 90)).truncate())
                .when_some(msg.pattern.as_ref(), |r, p| {
                    r.child(muted(tf!("匹配 {p}", "Match {p}")).truncate())
                })
                .when(msg.binary, |r| r.child(chip("HEX", AMBER)))
                .when(msg.truncated, |r| r.child(chip(tr("部分预览"), AMBER)))
                .child(spacer());
            if m.json {
                let id = msg.id;
                header = header.child(
                    segments()
                        .child(segment(
                            "packet-json",
                            "JSON",
                            m.pretty,
                            c,
                            move |s, w, c| s.messages.select(id, true, w, c),
                        ))
                        .child(segment(
                            "packet-raw",
                            tr("原文"),
                            !m.pretty,
                            c,
                            move |s, w, c| s.messages.select(id, false, w, c),
                        )),
                );
            }
            right = right.child(
                frame()
                    .h(relative(0.38))
                    .child(header.child(tool(
                        "copy-packet",
                        "copy",
                        tr("复制消息原文或十六进制预览"),
                        MUTED,
                        c,
                        |s, _, c| {
                            if let Some(msg) = s.messages.current() {
                                c.write_to_clipboard(ClipboardItem::new_string(msg.text.clone()));
                                s.note(tr("已复制消息"));
                            }
                        },
                    )))
                    .child(detail_editor(&m.editor)),
            );
        }
        right
            .child(muted(tr("仅保留最近 500 条或 4 MiB · 暂停显示时仍接收消息")).text_size(px(11.)))
    }
}
