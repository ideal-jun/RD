use super::*;
use desk_core::i18n::tr;
use desk_core::tf;
use desk_learning::{COMMANDS, GROUPS, HEADINGS, LABS, Lab, command};
use gpui_kit::{
    base::SelectableText,
    component::input::{IndentInline, OutdentInline},
};

const PROMPT: &str = "127.0.0.1:6379>";
const VIOLET: u32 = 0xc3a6ff;

fn link(
    id: impl Into<String>,
    color: u32,
    cx: &mut Cx,
    f: impl Fn(&mut Desk, &mut Window, &mut Cx) + 'static,
) -> Stateful<Div> {
    clickable(id, cx, f)
        .h(px(28.))
        .px_2()
        .gap(px(6.))
        .rounded_md()
        .text_size(px(12.))
        .text_color(palette::rgb(color))
        .hover(|r| r.bg(palette::rgb(HOVER)))
}

fn underline(on: bool) -> Div {
    div()
        .absolute()
        .bottom_0()
        .left_0()
        .right_0()
        .h(px(2.))
        .when(on, |r| r.bg(palette::rgb(BLUE)))
}

fn selectable(id: &'static str, text: &'static str) -> Div {
    div().min_w_0().child(SelectableText::new(id, text))
}

impl Desk {
    pub(super) fn learning_view(&self, window: &Window, cx: &mut Cx) -> Div {
        let compact = window.viewport_size().height < px(700.);
        let l = &self.learn;
        let lab = l.course.lab();
        let progress = &l.course.progress;
        let mut bar = row()
            .flex_1()
            .h_full()
            .pl(px(10.))
            .pr_4()
            .gap_3()
            .child(brand_mark(window.scale_factor()))
            .child(divider())
            .when(window.viewport_size().width >= px(1020.), |r| {
                r.child(muted(tr("学习中心")).text_size(px(13.)).mr_3())
            });
        for (title, icon, selected) in [
            (tr("命令大全"), "book-open", lab.is_none()),
            (tr("场景练习"), "flask-conical", lab.is_some()),
        ] {
            let color = if selected { BLUE } else { MUTED };
            bar = bar.child(
                clickable(title, cx, move |s, w, c| {
                    let id = if icon == "book-open" {
                        0
                    } else {
                        s.learn.last_lab
                    };
                    s.switch_lesson(id, w, c)
                })
                .relative()
                .h_full()
                .gap_2()
                .px_3()
                .text_color(palette::rgb(color))
                .hover(|r| r.bg(palette::rgb(CTRL)))
                .child(glyph(icon, 16., color))
                .child(title)
                .child(underline(selected)),
            );
        }
        bar = bar
            .child(spacer())
            .child(
                row()
                    .gap_1()
                    .child(glyph("shield-check", 16., GREEN))
                    .child(muted(tr("本地模拟")).text_color(palette::rgb(GREEN))),
            )
            .child(divider())
            .child(
                link("close-learn", FG, cx, Desk::close_learning)
                    .child(glyph("arrow-left", 15., MUTED))
                    .child(if self.tab == Tab::Home {
                        tr("返回首页")
                    } else {
                        tr("返回工作区")
                    })
                    .tooltip(|w, c| Tooltip::new(tr("返回 · F1")).build(w, c)),
            )
            .child(self.settings_button(cx));
        let title = TitleBar::new()
            .h(px(super::navigation::BAR_HEIGHT))
            .bg(palette::rgb(PANEL))
            .border_color(palette::rgb(EDGE))
            .child(bar);
        let status = if lab.is_some() {
            tf!(
                "已完成 {} / {} 个场景",
                "{} / {} exercises done",
                progress.completed.len(),
                LABS.len()
            )
        } else {
            tf!(
                "已练习 {} / {} 条命令",
                "{} / {} commands tried",
                progress.practiced.len(),
                COMMANDS.len()
            )
        };
        let footer = row()
            .h(px(31.))
            .px_4()
            .gap_3()
            .flex_shrink_0()
            .border_t_1()
            .border_color(palette::rgb(EDGE))
            .bg(palette::rgb(PANEL))
            .child(glyph("hard-drive", 14., MUTED))
            .child(muted(tr("仅操作练习数据")))
            .child(divider())
            .child(muted(status))
            .when(l.save_failed, |r| {
                r.child(muted(tr("进度暂存于本次会话")).text_color(palette::rgb(AMBER)))
            })
            .child(spacer())
            .child(muted(tr("Redis 7.2 常用语法")));
        let article = match lab {
            None => self.command_article(compact, cx),
            Some(lab) => self.exercise_article(lab, compact, cx),
        };
        let pad = if compact { 14. } else { 22. };
        let article_height = if compact {
            px(246.)
        } else {
            (window.viewport_size().height * 0.40).clamp(px(279.), px(322.))
        };
        let main = col()
            .flex_1()
            .h_full()
            .px(px(24.))
            .py(px(pad))
            .gap(px(if compact { 10. } else { 16. }))
            .child(
                col()
                    .id("learning-doc")
                    .h(article_height)
                    .flex_shrink_0()
                    .overflow_y_scroll()
                    .track_scroll(&l.article)
                    .child(article),
            )
            .child(self.practice_terminal(cx));
        col()
            .size_full()
            .child(title)
            .child(
                row()
                    .flex_1()
                    .min_h_0()
                    .items_start()
                    .child(self.learning_directory(cx))
                    .child(main),
            )
            .child(footer)
    }

    fn learning_directory(&self, cx: &mut Cx) -> Div {
        let l = &self.learn;
        let side = col()
            .h_full()
            .w(px(254.))
            .flex_shrink_0()
            .bg(palette::rgb(SIDE))
            .border_r_1()
            .border_color(palette::rgb(EDGE))
            .p(px(13.))
            .gap_2();
        if l.course.lab().is_some() {
            let mut topics = side.child(muted(tr("场景练习")).my_2().ml_2());
            for (i, lab) in LABS.iter().enumerate() {
                let on = i + 1 == l.course.active();
                let done = l.course.progress.completed.contains(&i);
                let color = if on { BLUE } else { FG };
                topics = topics.child(
                    clickable(format!("lesson-{i}"), cx, move |s, w, c| {
                        s.switch_lesson(i + 1, w, c)
                    })
                    .w_full()
                    .h(px(65.))
                    .px_3()
                    .gap_3()
                    .rounded_lg()
                    .when(on, |r| r.bg(palette::rgb(SELECT)))
                    .when(!on, |r| r.hover(|r| r.bg(palette::rgb(HOVER))))
                    .child(glyph(lab.icon, 18., color))
                    .child(
                        col()
                            .gap_1()
                            .child(label(tr(lab.title)).text_color(palette::rgb(color)))
                            .child(
                                mono(lab.commands)
                                    .text_size(px(11.))
                                    .text_color(palette::rgb(MUTED)),
                            ),
                    )
                    .child(spacer())
                    .when(done, |r| r.child(glyph("circle-check", 15., GREEN))),
                );
            }
            return topics
                .child(spacer())
                .child(muted(tr("每个场景有独立的数据和时钟。")).px_2().pb_2());
        }
        let query = val(&l.search, cx);
        let flat = !query.trim().is_empty() || l.filter != 0;
        let docs = l.filtered(&query);
        let mut filters = row()
            .w_full()
            .pb_2()
            .gap_1()
            .border_b_1()
            .border_color(palette::rgb(EDGE));
        for (i, title) in [tr("全部"), tr("收藏"), tr("练过")].into_iter().enumerate() {
            let on = l.filter == i;
            let color = if on { FG } else { MUTED };
            filters = filters.child(
                link(title, color, cx, move |s, w, c| {
                    s.learn.filter = i;
                    s.learn.directory.set_offset(Point::default());
                    s.learn.focus(w, c);
                })
                .flex_1()
                .justify_center()
                .when(i == 1, |r| {
                    r.child(glyph("star", 13., if on { AMBER } else { MUTED }))
                })
                .when(on, |r| {
                    r.bg(palette::rgb(HOVER)).font_weight(FontWeight::SEMIBOLD)
                })
                .child(title),
            );
        }
        let mut tree = col()
            .id("learn-tree")
            .flex_1()
            .overflow_y_scroll()
            .track_scroll(&l.directory)
            .gap(px(2.));
        if docs.is_empty() {
            let msg = if !query.is_empty() {
                tr("没有匹配的命令")
            } else if l.filter == 1 {
                tr("点击命令右上角的星标收藏")
            } else {
                tr("执行过的命令会显示在这里")
            };
            tree = tree.child(muted(msg).p_3());
        }
        for (i, group) in GROUPS.iter().enumerate() {
            let grouped = docs.iter().filter(|d| d.group == i);
            if !flat {
                let open = l.groups[i];
                tree = tree.child(
                    link(format!("learn-group-{i}"), FG, cx, move |s, _, _| {
                        s.learn.groups[i] = !open
                    })
                    .h(px(34.))
                    .gap_2()
                    .mt(px(2.))
                    .w_full()
                    .child(glyph(
                        if open {
                            "chevron-down"
                        } else {
                            "chevron-right"
                        },
                        12.,
                        MUTED,
                    ))
                    .child(glyph(group.icon, 15., MUTED))
                    .child(label(tr(group.title)))
                    .child(spacer())
                    .child(muted(grouped.clone().count().to_string())),
                );
                if !open {
                    continue;
                }
            }
            for &doc in grouped {
                let on = l.document.name == doc.name;
                let seen = l.course.progress.practiced.contains(doc.name);
                tree = tree.child(
                    clickable(format!("ref-{}", doc.name), cx, move |s, w, c| {
                        s.select_doc(doc, w, c)
                    })
                    .w_full()
                    .h(px(32.))
                    .pl(px(if flat { 10. } else { 24. }))
                    .pr_2()
                    .gap_2()
                    .rounded_md()
                    .when(on, |r| {
                        r.bg(palette::rgb(SELECT))
                            .border_l_2()
                            .border_color(palette::rgb(BLUE))
                    })
                    .when(!on, |r| r.hover(|r| r.bg(palette::rgb(HOVER))))
                    .child(
                        mono(doc.name)
                            .min_w(px(50.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(palette::rgb(if on { BLUE } else { FG })),
                    )
                    .child(
                        muted(tr(doc.title))
                            .truncate()
                            .when(on, |r| r.text_color(palette::rgb(BLUE))),
                    )
                    .child(spacer())
                    .when(seen, |r| r.child(glyph("check", 13., GREEN))),
                );
            }
        }
        side.child(
            div().h(px(35.)).flex_shrink_0().child(
                Input::new(&l.search)
                    .cleanable(true)
                    .prefix(glyph("search", 15., MUTED)),
            ),
        )
        .child(filters)
        .child(tree)
    }

    fn command_article(&self, compact: bool, cx: &mut Cx) -> Div {
        let l = &self.learn;
        let doc = l.document;
        let group = &GROUPS[doc.group];
        let fav = l.course.progress.favorites.contains(doc.name);
        let gap = if compact { 6. } else { 10. };
        let heading = row()
            .w_full()
            .gap_3()
            .child(
                mono(doc.name)
                    .text_size(px(if compact { 22. } else { 26. }))
                    .font_weight(FontWeight::BOLD),
            )
            .child(label(tr(doc.title)).text_size(px(17.)))
            .child(if doc.write {
                badge(tr("写入"), AMBER)
            } else {
                badge(tr("只读"), GREEN)
            })
            .child(spacer())
            .child(
                tool(
                    "lesson-favorite",
                    "star",
                    if fav {
                        tr("取消收藏")
                    } else {
                        tr("收藏命令")
                    },
                    if fav { AMBER } else { MUTED },
                    cx,
                    move |s, w, c| {
                        let set = &mut s.learn.course.progress.favorites;
                        if !set.remove(doc.name) {
                            set.insert(doc.name.to_string());
                        }
                        s.save_lessons();
                        s.learn.focus(w, c);
                    },
                )
                .when(fav, |r| r.bg(rgba(0xf5b87520))),
            );
        let meta = row()
            .gap_3()
            .child(muted(format!("{}  {}", tr(group.title), group.kind)))
            .child(divider())
            .child(muted(tf!("Redis {} 起", "Since Redis {}", doc.since)))
            .child(divider())
            .child(muted(tr("复杂度")))
            .child(
                mono(tr(doc.cost))
                    .text_size(px(12.))
                    .text_color(palette::rgb(0xb3bbca)),
            );
        let mut syntax = row()
            .gap_3()
            .px_3()
            .py(px(if compact { 7. } else { 10. }))
            .rounded_md()
            .bg(palette::rgb(CTRL))
            .child(muted(tr("常用写法")).flex_shrink_0())
            .child(
                mono(doc.name)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(palette::rgb(BLUE)),
            );
        let mut tokens = row().flex_wrap().font_family(MONO).gap_x(px(8.));
        for t in doc.syntax.split_whitespace() {
            tokens = tokens.child(
                div()
                    .when(
                        t.chars().filter(char::is_ascii_uppercase).count() >= 2,
                        |r| r.text_color(palette::rgb(VIOLET)),
                    )
                    .child(t),
            );
        }
        syntax = syntax.child(tokens);
        let mut tabs = row()
            .gap_5()
            .h(px(if compact { 30. } else { 35. }))
            .flex_shrink_0()
            .border_b_1()
            .border_color(palette::rgb(EDGE));
        for (i, name) in HEADINGS.iter().enumerate() {
            let on = l.detail == i;
            tabs = tabs.child(
                clickable(*name, cx, move |s, w, c| {
                    s.learn.detail = i;
                    s.learn.focus(w, c)
                })
                .h_full()
                .relative()
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette::rgb(if on { BLUE } else { MUTED }))
                .hover(|r| r.text_color(palette::rgb(FG)))
                .child(tr(name))
                .child(underline(on)),
            );
        }
        let info = col()
            .w_full()
            .flex_shrink_0()
            .gap(px(gap))
            .child(heading)
            .child(meta)
            .child(selectable("doc-summary", tr(doc.description)).line_height(px(21.)))
            .child(syntax)
            .child(tabs);
        let mut rows = col().gap(px(if compact { 4. } else { 7. })).flex_shrink_0();
        for (i, &(name, desc)) in doc.details[l.detail].iter().enumerate() {
            rows = rows.child(
                row()
                    .items_start()
                    .line_height(px(20.))
                    .gap_2()
                    .child(
                        mono(tr(name))
                            .w(px(124.))
                            .flex_shrink_0()
                            .font_weight(FontWeight::MEDIUM),
                    )
                    .child(
                        div()
                            .flex_1()
                            .text_color(palette::rgb(0xc7cedc))
                            .child(SelectableText::new(("definition", i), tr(desc))),
                    ),
            );
        }
        info.child(rows)
    }

    fn exercise_article(&self, lab: &'static Lab, compact: bool, cx: &mut Cx) -> Div {
        let course = &self.learn.course;
        let step = course.room().step();
        let n = lab.tasks.len();
        let passed = step == n;
        let mut info = col()
            .flex_shrink_0()
            .gap(px(if compact { 7. } else { 11. }))
            .child(
                row()
                    .gap_3()
                    .child(heading(tr(lab.title)).text_size(px(22.)))
                    .child(if passed {
                        badge(tr("挑战完成"), GREEN)
                    } else {
                        badge(tf!("第 {} / {n} 步", "Step {} / {n}", step + 1), BLUE)
                    })
                    .child(spacer())
                    .child(muted(tf!(
                        "{}   ·   独立模拟时钟",
                        "{}   ·   Simulated clock",
                        lab.commands
                    ))),
            );
        let mut meter = row().gap_2();
        for i in 0..n {
            meter = meter.child(div().flex_1().rounded_full().h(px(4.)).bg(palette::rgb(
                if i < step {
                    GREEN
                } else if i == step {
                    BLUE
                } else {
                    LINE
                },
            )));
        }
        info = info.child(meter);
        for (i, task) in lab.tasks.iter().enumerate() {
            let color = if i < step {
                GREEN
            } else if i == step {
                BLUE
            } else {
                MUTED
            };
            info = info.child(
                row()
                    .gap_3()
                    .h(px(21.))
                    .text_color(palette::rgb(color))
                    .when(i < step, |r| r.child(glyph("circle-check", 16., GREEN)))
                    .when(i >= step, |r| r.child(mono(format!("{:02}", i + 1))))
                    .child(tr(task.title)),
            );
        }
        let tip = course
            .task()
            .map(|task| tr(task.instruction))
            .unwrap_or(tr("挑战完成！可以重做本题，也可以选择其他场景。"));
        info.child(
            row()
                .gap_2()
                .px_3()
                .py_2()
                .rounded_md()
                .bg(palette::rgb(CTRL))
                .child(glyph("lightbulb", 15., AMBER))
                .child(selectable("task-instruction", tip).flex_1())
                .when(course.answer() == Some(":time 60"), |r| {
                    r.child(
                        link("forward", BLUE, cx, |s, w, c| {
                            s.submit_lesson(Some(":time 60"), w, c)
                        })
                        .child(tr("快进 60 秒")),
                    )
                }),
        )
    }

    fn sample_menu(&self, cx: &mut Cx) -> Stateful<Div> {
        let mut menu = col()
            .id("examples-menu")
            .absolute()
            .right(px(78.))
            .top(px(39.))
            .w(px(505.))
            .p(px(5.))
            .rounded_lg()
            .border_1()
            .border_color(palette::rgb(LINE))
            .bg(palette::rgb(PANEL))
            .shadow_lg()
            .occlude()
            .on_mouse_down_out(cx.listener(|s, _, _, c| {
                s.learn.examples = false;
                c.notify();
            }));
        let mut setups = std::collections::HashSet::new();
        let mut item = |title: String, line: &'static str, note: &'static str| {
            link(format!("sample-{title}"), FG, cx, move |s, w, c| {
                s.fill_sample(line, w, c)
            })
            .h(px(32.))
            .gap_2()
            .w_full()
            .child(muted(title).w(px(150.)))
            .child(mono(line).truncate().text_color(palette::rgb(BLUE)))
            .when(!note.is_empty(), |r| {
                r.tooltip(move |w, c| Tooltip::new(note).build(w, c))
            })
        };
        for ex in self.learn.document.examples {
            if let Some(setup) = ex.setup
                && setups.insert(setup)
            {
                menu = menu.child(item(
                    tf!("准备数据 · {}", "Setup · {}", tr(ex.title)),
                    setup,
                    tr("先执行这条命令准备练习数据"),
                ));
            }
            menu = menu.child(item(tr(ex.title).into(), ex.line, tr(ex.note)));
        }
        menu
    }

    fn practice_terminal(&self, cx: &mut Cx) -> Div {
        let l = &self.learn;
        let prompt = l.terminal();
        let lab = l.course.lab().is_some();
        let done = l.course.task().is_none();
        let mut header = row()
            .h(px(42.))
            .flex_shrink_0()
            .px_3()
            .gap_1()
            .bg(palette::rgb(PANEL))
            .border_b_1()
            .border_color(palette::rgb(EDGE))
            .child(glyph("square-terminal", 16., BLUE))
            .child(mono("redis-cli").ml_1().font_weight(FontWeight::SEMIBOLD))
            .child(spacer());
        if lab {
            if !done {
                header = header
                    .child(
                        link("hint", BLUE, cx, |s, w, c| {
                            s.submit_lesson(Some(":hint"), w, c)
                        })
                        .child(tr("提示")),
                    )
                    .child(
                        link("answer", BLUE, cx, |s, w, c| {
                            if let Some(answer) = s.learn.course.answer() {
                                s.fill_sample(answer, w, c)
                            }
                        })
                        .child(tr("填入答案")),
                    );
            }
            header = header.child(
                link("retry", FG, cx, move |s, w, c| {
                    s.submit_lesson(Some(if done { ":reset" } else { ":retry" }), w, c)
                })
                .child(glyph("rotate-ccw", 14., MUTED))
                .child(if done {
                    tr("重做本题")
                } else {
                    tr("重试")
                }),
            );
        } else {
            let sample = &l.document.examples[0];
            header = header
                .child(
                    link("insert-example", BLUE, cx, move |s, w, c| {
                        s.fill_sample(sample.line, w, c)
                    })
                    .child(glyph("corner-down-left", 14., BLUE))
                    .child(tr("填入示例"))
                    .tooltip(move |w, c| Tooltip::new(sample.line).build(w, c)),
                )
                .child(tool(
                    "examples",
                    "chevron-down",
                    tr("选择示例或准备数据"),
                    BLUE,
                    cx,
                    |s, _, _| s.learn.examples = !s.learn.examples,
                ));
        }
        header = header.child(divider().mx_1()).child(
            link("clear-lesson", MUTED, cx, Desk::clear_lesson)
                .child(glyph("eraser", 14., MUTED))
                .child(tr("清屏"))
                .tooltip(|w, c| Tooltip::new(tr("保留练习数据和输入历史 · Ctrl L")).build(w, c)),
        );
        let content = list(
            prompt.scroll.clone(),
            cx.processor(|s, i, _, _| s.terminal_item(i)),
        )
        .with_sizing_behavior(ListSizingBehavior::Infer)
        .w_full()
        .min_h_0()
        .flex_shrink(1.);
        let screen = col()
            .id("lesson-output")
            .flex_1()
            .px(px(16.))
            .py(px(10.))
            .overflow_hidden()
            .font_family(MONO)
            .text_size(px(14.))
            .line_height(px(22.))
            .cursor_text()
            .capture_action(cx.listener(|s, _: &IndentInline, w, c| {
                s.lesson_completion(false, w, c);
                c.stop_propagation();
            }))
            .capture_action(cx.listener(|s, _: &OutdentInline, w, c| {
                s.lesson_completion(true, w, c);
                c.stop_propagation();
            }))
            .on_click(cx.listener(|s, _, w, c| {
                if s.learn.terminal().selection.snapshot(c).is_none() {
                    s.learn.focus(w, c);
                }
            }))
            // Only history belongs to the virtual list. A focused Input must
            // have exactly one layout and one accessibility node per frame.
            .when(!l.course.room().log().is_empty(), |r| r.child(content))
            .child(self.lesson_prompt(cx));
        let input = val(&prompt.input, cx);
        let hint = if l.course.hints {
            input.split_whitespace().next().and_then(command)
        } else {
            None
        };
        let footer = row()
            .h(px(33.))
            .flex_shrink_0()
            .gap_3()
            .px_3()
            .border_t_1()
            .border_color(palette::rgb(EDGE))
            .child(muted(tr("↵ 执行")))
            .child(muted(tr("Tab 补全")))
            .child(muted(tr("↑ ↓ 历史")))
            .when_some(l.notice, |r, n| {
                r.child(muted(n).text_color(palette::rgb(AMBER)))
            })
            .when_some(hint.filter(|_| l.notice.is_none()), |r, d| {
                r.child(divider()).child(
                    mono(format!("{} {}", d.name, d.syntax))
                        .text_size(px(11.))
                        .text_color(palette::rgb(MUTED))
                        .truncate(),
                )
            })
            .child(spacer())
            .child(
                link("why", MUTED, cx, |s, w, c| {
                    s.submit_lesson(Some(":why"), w, c)
                })
                .child(mono(":why").text_color(palette::rgb(BLUE)))
                .child(tr("解释结果")),
            );
        col()
            .relative()
            .flex_1()
            .min_h(px(200.))
            .rounded_lg()
            .border_1()
            .border_color(palette::rgb(LINE))
            .bg(palette::rgb(CODE))
            .overflow_hidden()
            .child(header)
            .child(screen)
            .child(footer)
            .when(l.examples, |r| r.child(self.sample_menu(cx)))
    }
    fn lesson_prompt(&self, cx: &mut Cx) -> Div {
        let p = self.learn.terminal();
        let weak = cx.weak_entity();
        let input = Input::new(&p.input)
            .appearance(false)
            .px_0()
            .py_0()
            .h(px(23.))
            .font_family(MONO)
            .text_size(px(14.))
            .on_paste(move |item, w, c| {
                let Some(text) = item.text() else {
                    return false;
                };
                let line = text.trim_end_matches(['\r', '\n']);
                if line.contains(['\r', '\n']) || line.len() > 2048 {
                    let _ = weak.update(c, |s, c| {
                        s.learn.notice = Some(tr("请一次粘贴一条命令，最多 2048 字节"));
                        c.notify();
                    });
                    return true;
                }
                if line != text {
                    let _ = weak.update(c, |s, c| {
                        s.learn
                            .terminal()
                            .input
                            .update(c, |f, c| f.replace(line.to_string(), w, c))
                    });
                    return true;
                }
                false
            });
        row()
            .w_full()
            .flex_shrink_0()
            .h(px(26.))
            .gap(px(8.))
            .child(mono(PROMPT).text_color(palette::rgb(GREEN)).flex_shrink_0())
            .child(div().min_w_0().flex_1().child(input))
    }

    fn terminal_item(&self, index: usize) -> AnyElement {
        let p = self.learn.terminal();
        let ex = &self.learn.course.room().log()[index];
        let select = |n: usize, text: &str| {
            SelectableText::with_handle(
                ("learn-log", ex.id * 1024 + n),
                p.selection.clone(),
                text.to_string(),
            )
            .document_order((ex.id * 1024 + n) as u64)
        };
        let mut item = col().w_full().pb(px(5.)).gap(px(1.));
        let (cmd, tail) = ex.line.split_at(ex.line.find(' ').unwrap_or(ex.line.len()));
        item = item.child(
            row()
                .w_full()
                .items_start()
                .child(
                    mono(PROMPT)
                        .mr(px(8.))
                        .text_color(palette::rgb(GREEN))
                        .flex_shrink_0(),
                )
                .child(
                    div()
                        .text_color(palette::rgb(BLUE))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(select(0, cmd)),
                )
                .when(!tail.is_empty(), |r| {
                    r.child(div().flex_1().min_w_0().child(select(1, tail)))
                }),
        );
        for (i, line) in ex.output.lines().enumerate() {
            let color = if line.starts_with("(error)") || line == "Invalid argument(s)" {
                RED
            } else if line.starts_with("# ✓") || line == "OK" || line == "PONG" {
                GREEN
            } else if line.starts_with('#') || line == "(nil)" || line == "(empty array)" {
                MUTED
            } else if line.starts_with("(integer)") {
                AMBER
            } else {
                FG
            };
            item = item.child(
                div()
                    .w_full()
                    .text_color(palette::rgb(color))
                    .child(select(i + 2, line)),
            );
        }
        item.into_any_element()
    }
}
