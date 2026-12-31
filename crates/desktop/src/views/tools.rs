use super::*;
use crate::completion::Completion;
use desk_core::i18n::tr;
use desk_core::tf;
use gpui_kit::base::SelectableText;
use gpui_kit::component::input::{Enter, Escape, IndentInline, OutdentInline};

pub(super) fn trend(values: Vec<u64>, color: u32, height: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            if values.is_empty() {
                return;
            }
            let max = values.iter().copied().max().unwrap_or(0).max(1) as f32;
            let mut stroke = PathBuilder::stroke(px(1.5));
            let mut area = PathBuilder::fill();
            let width = bounds.size.width;
            let step = width / values.len().saturating_sub(1).max(1) as f32;
            let start = bounds.right() - step * values.len().saturating_sub(1) as f32;
            area.move_to(point(start, bounds.bottom()));
            for (i, v) in values.iter().enumerate() {
                let p = point(
                    start + step * i as f32,
                    bounds.bottom() - px(2.) - (bounds.size.height - px(5.)) * (*v as f32 / max),
                );
                if i == 0 {
                    stroke.move_to(p)
                } else {
                    stroke.line_to(p)
                }
                area.line_to(p);
                if i == values.len() - 1 {
                    window.paint_quad(
                        fill(
                            Bounds::new(p - point(px(2.), px(2.)), size(px(4.), px(4.))),
                            palette::rgb(color),
                        )
                        .corner_radii(px(2.)),
                    );
                }
            }
            area.line_to(point(bounds.right(), bounds.bottom()));
            area.close();
            if let Ok(path) = area.build() {
                window.paint_path(path, rgba((color << 8) | 0x1a));
            }
            if let Ok(path) = stroke.build() {
                window.paint_path(path, palette::rgb(color));
            }
        },
    )
    .w_full()
    .h(px(height))
}
fn screen(title: &str, description: &str) -> Div {
    col()
        .size_full()
        .px(px(26.))
        .py(px(24.))
        .gap(px(16.))
        .child(
            col()
                .gap_2()
                .child(heading(title))
                .child(muted(description)),
        )
}
pub(super) fn surface() -> Div {
    col()
        .rounded(px(9.))
        .border_1()
        .border_color(palette::rgb(EDGE))
        .bg(palette::rgb(PANEL))
        .overflow_hidden()
}
impl Desk {
    pub(super) fn workspace(&self, cx: &mut Cx) -> Div {
        if self.connecting && self.active.is_none() {
            return self.connecting_view(cx);
        }
        match self.tab {
            Tab::Home => self.connections_home(cx),
            Tab::Settings => self.settings_view(cx),
            Tab::Data => self.data_workspace(cx),
            Tab::Console => self.console(cx),
            Tab::Slow => self.slow(cx),
            Tab::Operations => self.operations_view(cx),
            Tab::Monitor => self.monitor(cx),
            Tab::Messages => self.message_view(cx),
            Tab::Journal => self.journal_view(cx),
        }
    }
    fn replace_token(
        &mut self,
        edit: (std::ops::Range<usize>, String),
        w: &mut Window,
        cx: &mut Cx,
    ) {
        let (range, text) = edit;
        self.cmd.update(cx, |field, cx| {
            field.set_selected_range(range, cx);
            field.replace(text, w, cx);
            field.focus(w, cx);
        });
        cx.notify();
    }

    fn complete_command(&mut self, reverse: bool, w: &mut Window, cx: &mut Cx) {
        if self.confirm.is_some() || !self.console_visible() {
            return;
        }
        let field = self.cmd.read(cx);
        if !field.selected_range().is_empty()
            || self
                .cmd
                .update(cx, |field, cx| field.marked_text_range(w, cx).is_some())
        {
            return;
        }
        let edit = if let Some(active) = &mut self.completion
            && active.choices.len() > 1
        {
            active.step(reverse)
        } else {
            let field = self.cmd.read(cx);
            let Some(mut active) =
                Completion::with_keys(&field.value(), field.cursor(), self.keys.keys())
            else {
                return;
            };
            let index = if reverse { active.choices.len() - 1 } else { 0 };
            let edit = active.choose(index);
            self.completion = Some(active);
            edit
        };
        cx.stop_propagation();
        self.replace_token(edit, w, cx);
    }

    fn command_hints(&self, cx: &mut Cx) -> Div {
        let mut hints = row().h(px(25.)).gap_2().flex_shrink_0();
        let mut words = row().flex_1().gap_2().overflow_hidden();
        let (commands, start) = if let Some(active) = &self.completion {
            let count = active.choices.len();
            let start = (active.index / 3) * 3;
            hints = hints.child(muted(tf!(
                "候选 {}/{}",
                "{} of {}",
                active.index + 1,
                count
            )));
            (
                active.choices[start..(start + 3).min(count)].to_vec(),
                Some(start),
            )
        } else {
            hints = hints.child(muted(tr("快速填入")));
            (
                ["PING", "DBSIZE", "INFO memory", "SCAN 0 COUNT 20"]
                    .map(str::to_owned)
                    .to_vec(),
                None,
            )
        };
        for (i, cmd) in commands.into_iter().enumerate() {
            let title = preview(&cmd, 48);
            let candidate = start.map(|first| first + i);
            let on = self
                .completion
                .as_ref()
                .is_some_and(|active| Some(active.index) == candidate);
            words = words.child(
                clickable(format!("hint-{i}"), cx, move |s, w, c| {
                    if let Some(index) = candidate {
                        if let Some(mut active) = s.completion.take()
                            && active.choices.get(index) == Some(&cmd)
                        {
                            s.replace_token(active.choose(index), w, c);
                        }
                    } else {
                        s.fill_command(cmd.clone(), w, c);
                    }
                })
                .when(!on, |r| r.flex_shrink(1.))
                .h(px(25.))
                .px_2()
                .bg(palette::rgb(if on { SELECT } else { CTRL }))
                .rounded_md()
                .hover(|r| r.bg(palette::rgb(HOVER)))
                .child(
                    mono(title)
                        .truncate()
                        .text_size(px(11.))
                        .text_color(palette::rgb(if on { FG } else { BLUE })),
                ),
            );
        }
        hints
            .child(words)
            .when_some(self.completion.as_ref(), |r, active| {
                r.child(
                    muted(if active.choices.len() > 1 {
                        tr("Tab 下一项 · Shift+Tab 上一项 · Esc 还原")
                    } else {
                        tr("Esc 还原")
                    })
                    .text_size(px(11.)),
                )
            })
    }

    fn console_input(&self, cx: &mut Cx) -> Div {
        div()
            .flex_1()
            .min_w_0()
            .capture_action(
                cx.listener(|s, _: &IndentInline, w, c| s.complete_command(false, w, c)),
            )
            .capture_action(
                cx.listener(|s, _: &OutdentInline, w, c| s.complete_command(true, w, c)),
            )
            .capture_action(cx.listener(|s, _: &Escape, w, c| {
                if s.confirm.is_none()
                    && let Some(active) = s.completion.take()
                {
                    c.stop_propagation();
                    s.replace_token(active.cancel(), w, c);
                }
            }))
            .child(
                Input::new(&self.cmd)
                    .appearance(false)
                    .px_0()
                    .py_0()
                    .h(px(23.))
                    .font_family(MONO)
                    .text_size(px(14.)),
            )
    }
    fn recent_commands(&self, cx: &mut Cx) -> Div {
        let items = &self.console.recall.items;
        let mut list = col()
            .id("recent-commands")
            .flex_1()
            .overflow_y_scroll()
            .gap_1()
            .p_2();
        for (i, record) in items.iter().enumerate() {
            list = list.child(
                clickable(format!("recall-{i}"), cx, move |s, w, c| {
                    if let Some(record) = s.console.recall.items.get(i) {
                        s.fill_command(record.line.clone(), w, c);
                        s.console.recall.reset();
                    }
                })
                .gap_2()
                .h(px(32.))
                .px_2()
                .rounded_md()
                .hover(|r| r.bg(palette::rgb(HOVER)))
                .child(dot(if record.ok { GREEN } else { RED }))
                .child(
                    mono(preview(&record.line, 60))
                        .flex_1()
                        .text_size(px(12.))
                        .truncate(),
                )
                .child(
                    muted(format!("{:.1} ms", record.elapsed.as_secs_f64() * 1000.))
                        .text_size(px(10.)),
                ),
            );
        }
        surface()
            .w(px(234.))
            .h_full()
            .flex_shrink_0()
            .child(
                row()
                    .gap_2()
                    .px_3()
                    .h(px(42.))
                    .border_b_1()
                    .border_color(palette::rgb(EDGE))
                    .child(glyph("rotate-ccw-clock", 15., MUTED))
                    .child(label(tr("本次会话")))
                    .child(muted(items.len().to_string()))
                    .child(spacer())
                    .child(tool(
                        "favorites-commands",
                        "star",
                        tr("收藏的查询"),
                        AMBER,
                        cx,
                        |s, w, c| s.open_section(library::Section::Favorites, 3, w, c),
                    ))
                    .child(tool(
                        "history-commands",
                        "clock-3",
                        tr("查询历史"),
                        BLUE,
                        cx,
                        |s, w, c| s.open_section(library::Section::Recent, 3, w, c),
                    ))
                    .child(tool(
                        "clear-recall",
                        "trash",
                        tr("清空本次会话命令列表"),
                        MUTED,
                        cx,
                        |s, _, _| s.console.recall = Default::default(),
                    )),
            )
            .when(items.is_empty(), |r| {
                r.child(
                    muted(tr("执行常用命令后，点击记录可回填到输入框。"))
                        .p_4()
                        .line_height(px(20.)),
                )
            })
            .child(list)
            .child(
                muted(tr("最近 50 条 · 常用查询另记入历史"))
                    .text_size(px(11.))
                    .px_3()
                    .py_2(),
            )
    }
    fn cli_row(&self, index: usize) -> AnyElement {
        let state = &self.console;
        let line = &state.transcript.lines[index];
        let text = &line.text;
        let color = if line.error {
            RED
        } else if line.prompt.is_some() {
            BLUE
        } else if matches!(text.as_str(), "OK" | "PONG") {
            GREEN
        } else if text.starts_with("(integer)") {
            AMBER
        } else if matches!(text.as_str(), "(nil)" | "(empty array)") {
            MUTED
        } else {
            FG
        };
        row()
            .w_full()
            .items_start()
            .min_h(px(22.))
            .when_some(line.prompt.as_ref(), |r, prompt| {
                r.pt_1().child(
                    mono(prompt)
                        .text_color(palette::rgb(GREEN))
                        .mr(px(8.))
                        .flex_shrink_0(),
                )
            })
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .text_color(palette::rgb(color))
                    .child(
                        SelectableText::with_handle(
                            ("console-line", line.id),
                            state.selection.clone(),
                            text.clone(),
                        )
                        .document_order(line.id as u64),
                    ),
            )
            .into_any_element()
    }
    pub(super) fn dock_console(&self, cx: &mut Cx) -> Div {
        let state = &self.console;
        let history = list(
            state.scroll.clone(),
            cx.processor(|s, i, _, _| s.cli_row(i)),
        )
        .with_sizing_behavior(ListSizingBehavior::Infer)
        .w_full()
        .min_h_0()
        .flex_shrink(1.);
        let prompt = row()
            .w_full()
            .flex_shrink_0()
            .gap(px(8.))
            .h(px(27.))
            .mt_1()
            .child(
                mono(self.cli_prompt())
                    .flex_shrink_0()
                    .text_color(palette::rgb(GREEN)),
            )
            .child(self.console_input(cx))
            .when_some(library::query(&val(&self.cmd, cx)), |r, item| {
                r.child(self.favorite_button("star-query", item, cx))
            })
            .when(!val(&self.cmd, cx).is_empty(), |r| {
                r.child(tool(
                    "cli-run",
                    "corner-down-left",
                    tr("执行"),
                    MUTED,
                    cx,
                    Desk::execute,
                ))
            });
        let screen = col()
            .id("cli-screen")
            .flex_1()
            .overflow_hidden()
            .px(px(15.))
            .py(px(9.))
            .cursor_text()
            .font_family(MONO)
            .text_size(px(14.))
            .line_height(px(22.))
            .on_click(cx.listener(|s, _, w, c| {
                if s.console.selection.snapshot(c).is_none() {
                    s.cmd.update(c, |f, c| f.focus(w, c));
                }
            }))
            .when(!state.transcript.lines.is_empty(), |r| r.child(history))
            .child(prompt)
            .when(self.completion.is_some(), |r| {
                r.child(self.command_hints(cx))
            });
        let footer = row()
            .flex_shrink_0()
            .h(px(28.))
            .px_3()
            .gap_3()
            .child(muted(tr("Tab 补全")).text_size(px(11.)))
            .child(muted(tr("↑ ↓ 历史")).text_size(px(11.)))
            .child(muted(tf!("Ctrl L 清屏", "Ctrl L Clear")).text_size(px(11.)))
            .child(spacer())
            .when(state.running.is_some(), |r| r.child(muted(tr("等待响应…"))))
            .when_some(
                state.last.as_ref().filter(|_| state.running.is_none()),
                |r, res| {
                    r.when(res.total > 0, |r| {
                        r.child(muted(&res.node).truncate().text_size(px(11.)))
                            .child(
                                muted(format!("{:.2} ms", res.elapsed.as_secs_f64() * 1000.))
                                    .text_size(px(11.)),
                            )
                    })
                    .child(tool(
                        "copy-last",
                        "copy",
                        tr("复制返回结果"),
                        MUTED,
                        cx,
                        |s, _, c| {
                            if let Some(res) = &s.console.last {
                                c.write_to_clipboard(ClipboardItem::new_string(res.text.clone()));
                            }
                        },
                    ))
                },
            );
        col()
            .flex_1()
            .bg(palette::rgb(CODE))
            .child(screen)
            .child(footer)
    }
    fn console(&self, cx: &mut Cx) -> Div {
        let state = &self.console;
        let multi = state.multi;
        let result = state.result.as_ref();
        let shortcut = if cfg!(target_os = "macos") {
            "⌘ Enter"
        } else {
            "Ctrl+Enter"
        };
        let desc = tf!(
            "{shortcut} 执行 · 每行一条独立命令，# 开头为注释。出错即停，已执行的命令不会回滚。",
            "{shortcut} Run · One command per line. # starts a comment. Stops on error without rollback."
        );
        let run = if let Some(progress) = &state.running {
            let text = if progress.cancelled() {
                tr("等待当前命令结束")
            } else if progress.total > 1 {
                tr("停止后续命令")
            } else {
                tr("执行中…")
            };
            button("stop-script", text, ButtonStyle::Default, cx, |s, _, _| {
                if let Some(p) = &s.console.running
                    && p.total > 1
                {
                    p.cancel();
                }
            })
            .text_color(palette::rgb(AMBER))
        } else {
            btn("run", "", true, cx, |s, w, c| s.execute(w, c))
                .child(glyph("play", 13., 0xffffff))
                .child(tr("执行脚本"))
        };
        let title = row()
            .gap_3()
            .child(heading(tr("命令控制台")))
            .child(
                segments()
                    .child(segment("one", tr("终端"), !multi, cx, |s, w, c| {
                        s.console_mode(false, w, c)
                    }))
                    .child(segment("many", tr("多行脚本"), multi, cx, |s, w, c| {
                        s.console_mode(true, w, c)
                    })),
            )
            .child(spacer())
            .when(self.locked, |r| r.child(badge(tr("只读"), AMBER)))
            .child(
                btn("learn-command", "", false, cx, Desk::open_learning)
                    .gap_2()
                    .child(glyph("book-open", 14., BLUE))
                    .child(tr("学习中心"))
                    .tooltip(|w, c| Tooltip::new(tr("F1 查看当前命令用法")).build(w, c)),
            )
            .child(tool(
                "toggle-history",
                "rotate-ccw-clock",
                tr("显示或隐藏会话记录"),
                if state.expanded { BLUE } else { MUTED },
                cx,
                |s, _, _| s.console.expanded = !s.console.expanded,
            ));
        if !multi {
            let title = title.child(tool(
                "cli-clear",
                "eraser",
                tr("清屏"),
                MUTED,
                cx,
                |s, w, c| {
                    s.console.clear_screen();
                    s.console_mode(false, w, c);
                },
            ));
            return col().size_full().px_4().py_3().gap_3().child(title).child(
                row()
                    .flex_1()
                    .min_h_0()
                    .gap_3()
                    .child(surface().flex_1().h_full().child(self.dock_console(cx)))
                    .when(state.expanded, |r| r.child(self.recent_commands(cx))),
            );
        }
        let body = col()
            .size_full()
            .px(px(24.))
            .py(px(20.))
            .gap_3()
            .child(title)
            .child(muted(desc));
        let body = body
            .child(
                surface()
                    .capture_action(cx.listener(|s, action: &Enter, w, c| {
                        if action.secondary {
                            c.stop_propagation();
                            w.prevent_default();
                            if !s
                                .console
                                .script
                                .update(c, |e, c| e.marked_text_range(w, c).is_some())
                            {
                                s.execute(w, c);
                                c.notify();
                            }
                        }
                    }))
                    .h(px(143.))
                    .flex_shrink_0()
                    .bg(palette::rgb(CODE))
                    .py_2()
                    .child(
                        Editor::new(&state.script)
                            .appearance(false)
                            .bordered(false)
                            .h(relative(1.))
                            .line_height(px(22.)),
                    ),
            )
            .child(
                row()
                    .gap_2()
                    .child(muted(tr("最多 100 条  ·  不支持跨行事务和切换 DB")))
                    .child(spacer())
                    .child(run),
            );
        let header = row()
            .px_3()
            .h(px(42.))
            .flex_shrink_0()
            .gap_2()
            .bg(palette::rgb(PANEL))
            .border_b_1()
            .border_color(palette::rgb(EDGE))
            .child(glyph("square-terminal", 15., MUTED))
            .child(label(tr("返回结果")))
            .when_some(self.active.as_ref(), |r, p| {
                r.child(badge(format!("DB {}", p.db), BLUE))
            })
            .when_some(state.running.as_ref(), |r, p| {
                r.child(badge(
                    tf!("执行中  {}/{}", "Running  {}/{}", p.done(), p.total),
                    BLUE,
                ))
            })
            .when_some(result, |r, res| {
                r.when(!state.running.is_some(), |r| {
                    r.child(badge(
                        if res.error {
                            tr("已停止")
                        } else {
                            tr("成功")
                        },
                        if res.error { RED } else { GREEN },
                    ))
                    .when(res.total > 1, |r| {
                        r.child(muted(format!("{}/{}", res.completed, res.total)))
                    })
                    .when(res.total > 0, |r| {
                        r.child(muted(format!(
                            "{:.2} ms",
                            res.elapsed.as_secs_f64() * 1000.
                        )))
                    })
                    .child(muted(&res.node).truncate())
                })
                .child(spacer())
                .child(tool(
                    "copy-res",
                    "copy",
                    tr("复制返回结果"),
                    MUTED,
                    cx,
                    |s, _, c| {
                        if let Some(res) = &s.console.result {
                            c.write_to_clipboard(ClipboardItem::new_string(res.text.clone()));
                            s.note(tr("已复制返回结果"));
                        }
                    },
                ))
                .child(tool(
                    "clear-res",
                    "x",
                    tr("清空结果"),
                    MUTED,
                    cx,
                    |s, w, c| {
                        s.console.result = None;
                        s.console.output = value_editor(w, c);
                    },
                ))
            });
        let mut output = surface()
            .flex_1()
            .h_full()
            .bg(palette::rgb(CODE))
            .child(header);
        output = match result {
            Some(res) if res.total == 0 => output.child(
                mono(preview(&res.text, 500))
                    .text_color(palette::rgb(RED))
                    .p_4(),
            ),
            Some(_) => output.child(
                col().flex_1().py_2().child(
                    Editor::new(&state.output)
                        .appearance(false)
                        .bordered(false)
                        .readonly(true)
                        .h(relative(1.))
                        .text_size(px(13.))
                        .line_height(px(22.)),
                ),
            ),
            None => output.child(
                row()
                    .p_4()
                    .gap_2()
                    .child(glyph("chevron-right", 15., GREEN))
                    .child(muted(if state.running.is_some() {
                        tr("等待响应…")
                    } else {
                        tr("等待执行命令")
                    })),
            ),
        };
        body.child(
            row()
                .flex_1()
                .min_h_0()
                .gap_3()
                .child(output)
                .when(state.expanded, |r| r.child(self.recent_commands(cx))),
        )
    }

    fn slow(&self, cx: &mut Cx) -> Div {
        let count = self
            .logs
            .iter()
            .filter(|l| matches!(l, SlowEntry::Query { .. }))
            .count();
        let mut list = col()
            .id(("log-list", self.uid as usize))
            .flex_1()
            .overflow_y_scroll();
        for entry in &self.logs {
            let line = row()
                .px_4()
                .gap_3()
                .h(px(42.))
                .flex_shrink_0()
                .border_b_1()
                .border_color(palette::rgb(EDGE));
            list =
                list.child(match entry {
                    SlowEntry::Query {
                        node,
                        time,
                        micros,
                        command,
                    } => {
                        let stamp = chrono::DateTime::from_timestamp(*time, 0)
                            .map(|v| {
                                v.with_timezone(&chrono::Local)
                                    .format("%m-%d %H:%M:%S")
                                    .to_string()
                            })
                            .unwrap_or_else(|| "—".to_owned());
                        let duration = if *micros < 1000 {
                            format!("{micros} µs")
                        } else {
                            format!("{:.2} ms", *micros as f64 / 1000.)
                        };
                        line.text_size(px(12.))
                            .child(mono(stamp).w(px(140.)).text_color(palette::rgb(MUTED)))
                            .child(mono(node).flex_1().truncate())
                            .child(
                                mono(command)
                                    .w(px(125.))
                                    .text_color(palette::rgb(BLUE))
                                    .truncate(),
                            )
                            .child(mono(duration).w(px(110.)).text_right().text_color(
                                palette::rgb(if *micros > 100_000 { RED } else { AMBER }),
                            ))
                    }
                    SlowEntry::Empty(node) => line
                        .child(mono(node).text_size(px(12.)))
                        .child(muted(tr("暂无慢查询"))),
                    SlowEntry::Error(node, err) => line
                        .child(glyph("circle-alert", 15., RED))
                        .child(mono(node).text_size(px(12.)))
                        .child(muted(err).text_color(palette::rgb(RED)).truncate()),
                });
        }
        screen(
            tr("慢查询"),
            tr("节点全部 DB · 每个节点最多显示最近 50 条记录，命令参数已隐藏。"),
        )
        .child(
            row()
                .gap_2()
                .child(muted(if self.logs_loading {
                    tr("正在读取慢查询…").to_owned()
                } else {
                    tf!("共 {count} 条记录", "{count} entries")
                }))
                .child(spacer())
                .child(
                    btn("refresh-log", "", false, cx, |s, _, _| s.fetch_logs())
                        .child(glyph("refresh-cw", 13., MUTED))
                        .child(tr("刷新")),
                ),
        )
        .child(
            surface()
                .flex_1()
                .bg(palette::rgb(BG))
                .child(
                    row()
                        .bg(palette::rgb(PANEL))
                        .px_4()
                        .gap_3()
                        .h(px(40.))
                        .border_b_1()
                        .border_color(palette::rgb(EDGE))
                        .child(muted(tr("本地时间")).w(px(140.)))
                        .child(muted(tr("来源节点")).flex_1())
                        .child(muted(tr("命令")).w(px(125.)))
                        .child(muted(tr("耗时")).w(px(110.)).text_right()),
                )
                .child(list),
        )
    }
    fn monitor(&self, cx: &mut Cx) -> Div {
        let mut nodes = col()
            .id(("charts", self.uid as usize))
            .flex_1()
            .overflow_y_scroll()
            .gap(px(14.));
        let mut names = self.history.keys().collect::<Vec<_>>();
        names.sort();
        if names.is_empty() {
            nodes = nodes.child(muted(tr("正在采集节点数据…")));
        }
        for name in names {
            let h = &self.history[name];
            let Some(last) = h.back() else { continue };
            let caps = &last.capabilities;
            let label = caps
                .version
                .as_ref()
                .map(|v| format!("Redis {v}"))
                .unwrap_or_else(|| tf!("版本未知", "Version unknown"));
            let expanded = self.expanded_server.as_ref() == Some(name);
            let addr = name.clone();
            nodes = nodes.child(
                row()
                    .gap_2()
                    .flex_shrink_0()
                    .child(glyph("server", 15., MUTED))
                    .child(mono(name).text_size(px(12.)))
                    .child(
                        clickable(format!("server-version-{name}"), cx, move |s, _, _| {
                            s.expanded_server = (!expanded).then(|| addr.clone());
                        })
                        .gap_1()
                        .px_1()
                        .rounded_md()
                        .hover(|r| r.bg(palette::rgb(HOVER)))
                        .child(muted(label))
                        .child(glyph(
                            if expanded {
                                "chevron-up"
                            } else {
                                "chevron-down"
                            },
                            13.,
                            MUTED,
                        )),
                    )
                    .child(spacer())
                    .child(muted(tf!("{} 个采样点", "{} samples", h.len()))),
            );
            if expanded {
                let commands = [
                    ("COPY", caps.copy),
                    ("PEXPIRETIME", caps.pexpiretime),
                    ("HPTTL", caps.hpttl),
                    ("HSETEX", caps.hsetex),
                    ("JSON.SET", caps.json_set),
                    ("EVAL", caps.eval),
                    ("DUMP", caps.dump),
                    ("RESTORE", caps.restore),
                ];
                let legend = tf!(
                    "服务器命令 · ✓ 支持   × 不支持   ? 未知（执行权限另计）",
                    "Server commands · ✓ Available   × Unavailable   ? Unknown (permissions may vary)"
                );
                let items = commands.into_iter().map(|(command, state)| {
                    let (symbol, color) = match state {
                        Some(true) => ("✓", GREEN),
                        Some(false) => ("×", MUTED),
                        None => ("?", AMBER),
                    };
                    badge(format!("{symbol} {command}"), color)
                });
                nodes = nodes.child(
                    col()
                        .flex_shrink_0()
                        .gap_2()
                        .child(muted(legend))
                        .child(row().flex_wrap().gap_2().children(items)),
                );
            }
            if !last.error.is_empty() {
                nodes = nodes.child(muted(&last.error).text_color(palette::rgb(RED)));
                continue;
            }
            for (i, (title, icon, color)) in [
                (tr("内存使用量"), "memory-stick", BLUE),
                (tr("客户端连接数"), "users-round", GREEN),
                (tr("每秒命令数"), "activity", 0xc3a6ff),
            ]
            .into_iter()
            .enumerate()
            {
                let metric = |m: &Metrics| match i {
                    0 => m.memory,
                    1 => m.clients,
                    _ => m.ops,
                };
                let fmt = |v| {
                    if i == 0 {
                        format!("{:.2} MiB", v as f64 / 1048576.)
                    } else {
                        format!("{v}")
                    }
                };
                let values = h.iter().map(metric).collect::<Vec<_>>();
                let peak = values.iter().copied().max().unwrap_or(0);
                let chart = col()
                    .flex_1()
                    .relative()
                    .gap(px(26.))
                    .children((0..4).map(|_| div().h(px(1.)).bg(palette::rgb(EDGE))))
                    .child(div().absolute().inset_0().child(trend(values, color, 82.)));
                nodes = nodes.child(
                    surface().flex_shrink_0().child(
                        row()
                            .h(px(132.))
                            .px(px(22.))
                            .gap_4()
                            .child(
                                col()
                                    .gap_2()
                                    .w(px(166.))
                                    .child(
                                        row()
                                            .gap_2()
                                            .child(glyph(icon, 15., color))
                                            .child(muted(title)),
                                    )
                                    .child(
                                        heading(fmt(metric(last)))
                                            .text_size(px(23.))
                                            .text_color(palette::rgb(color)),
                                    )
                                    .child(
                                        muted(tf!("峰值  {}", "Peak  {}", fmt(peak)))
                                            .text_size(px(11.)),
                                    ),
                            )
                            .child(chart),
                    ),
                );
            }
        }
        screen(
            tr("实时监控"),
            tr("节点全部 DB · 空闲时每 3 秒采样，保留最近 60 个采样点。"),
        )
        .child(nodes)
    }
}
