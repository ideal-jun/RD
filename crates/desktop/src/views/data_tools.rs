use super::navigation::display_key;
use super::*;
use crate::management::{FilterForm, Results, Review, Sheet, TaskKind};
use desk_core::i18n::tr;
use desk_core::tf;
use desk_redis_client::{ExpirationFilter, KeyFilter};

fn compact(
    id: &'static str,
    icon: &'static str,
    title: &'static str,
    color: u32,
    cx: &mut Cx,
    f: impl Fn(&mut Desk, &mut Window, &mut Cx) + 'static,
) -> Stateful<Div> {
    clickable(id, cx, f)
        .h(px(27.))
        .flex_1()
        .justify_center()
        .gap(px(5.))
        .text_size(px(12.))
        .rounded(px(5.))
        .text_color(palette::rgb(color))
        .hover(|s| s.bg(palette::rgb(HOVER)))
        .child(glyph(icon, 14., color))
        .child(title)
}
fn help(text: impl Into<String>, color: u32) -> Div {
    row()
        .gap_2()
        .p_2()
        .rounded_md()
        .bg(rgba((color << 8) | 0x12))
        .child(glyph("circle-alert", 14., color))
        .child(muted(text).flex_1().text_color(palette::rgb(color)))
}
impl Desk {
    pub(super) fn data_toolbar(&self, cx: &mut Cx) -> Div {
        let line = row().mx_3().mt_2().gap_1().flex_shrink_0().h(px(29.));
        if self.tools.selecting {
            let all = self.keys.len() > 0 && self.keys.len() == self.tools.selected.len();
            return line
                .child(
                    compact(
                        "select-all",
                        if all { "square-check" } else { "square" },
                        if all { tr("清空") } else { tr("全选") },
                        BLUE,
                        cx,
                        |s, _, _| s.live.database.tools.toggle(s.live.database.keys.keys()),
                    )
                    .tooltip(|w, c| Tooltip::new(tr("仅包含当前已加载的 Key")).build(w, c)),
                )
                .child(
                    muted(tf!("已选 {}", "{} selected", self.tools.selected.len()))
                        .text_color(palette::rgb(FG))
                        .truncate(),
                )
                .child(compact(
                    "end-selection",
                    "x",
                    tr("退出"),
                    MUTED,
                    cx,
                    |s, _, _| s.tools.clear_selection(),
                ));
        }
        let active = self.search.filter != KeyFilter::default();
        line.child(
            compact(
                "filter-keys",
                "funnel",
                tr("筛选"),
                if active { BLUE } else { MUTED },
                cx,
                |s, w, c| s.show_filters(w, c),
            )
            .when(active, |r| r.bg(palette::rgb(SELECT)).child(dot(BLUE)))
            .tooltip(|w, c| Tooltip::new(tr("高级筛选 · 类型与剩余时间")).build(w, c)),
        )
        .child(divider())
        .child(
            compact("bulk", "list-checks", tr("批量"), MUTED, cx, |s, w, c| {
                s.tools.selecting = true;
                w.focus(&s.focus, c);
            })
            .tooltip(|w, c| {
                Tooltip::new(tr(
                    "按住 Cmd / Ctrl 多选，Shift 连选，可复制、导出、修改 TTL 或删除",
                ))
                .build(w, c)
            }),
        )
        .child(divider())
        .child(compact(
            "import",
            "file-up",
            tr("导入"),
            MUTED,
            cx,
            |s, w, c| s.choose_import(w, c),
        ))
    }
    pub(super) fn filter_summary(&self, cx: &mut Cx) -> Div {
        let f = &self.search.filter;
        let mut parts = f
            .kinds
            .iter()
            .map(|k| type_style(k).0.to_string())
            .collect::<Vec<_>>();
        match f.expiration {
            ExpirationFilter::Any => (),
            ExpirationFilter::Permanent => parts.push(tr("永久").into()),
            ExpirationFilter::Timed { min, max } => parts.push(match (min, max) {
                (None, None) => tr("有过期时间").into(),
                (Some(a), None) => tf!("≥ {a} 秒", "≥ {a} s"),
                (None, Some(b)) => tf!("≤ {b} 秒", "≤ {b} s"),
                (Some(a), Some(b)) => tf!("{a}–{b} 秒", "{a}–{b} s"),
            }),
        }
        let summary = parts.join(" · ");
        row()
            .h(px(28.))
            .mx_3()
            .mt_1()
            .flex_shrink_0()
            .rounded_md()
            .bg(palette::rgb(SELECT))
            .child(
                clickable("filter-summary", cx, |s, w, c| s.show_filters(w, c))
                    .flex_1()
                    .pl_2()
                    .h_full()
                    .child(
                        muted(summary.clone())
                            .truncate()
                            .text_color(palette::rgb(BLUE)),
                    )
                    .tooltip(move |w, c| Tooltip::new(summary.clone()).build(w, c)),
            )
            .child(tool(
                "clear-metadata",
                "x",
                tr("清除类型和过期条件"),
                BLUE,
                cx,
                |s, _, _| {
                    s.search.filter = KeyFilter::default();
                    s.keys.clear(true);
                    s.refresh_keys()
                },
            ))
    }
    pub(super) fn selection_footer(&self, cx: &mut Cx) -> Div {
        let n = self.tools.selected.len();
        col()
            .flex_shrink_0()
            .border_t_1()
            .border_color(palette::rgb(EDGE))
            .bg(palette::rgb(PANEL))
            .gap_2()
            .p_3()
            .child(
                row()
                    .gap_1()
                    .child(muted(tf!("已选 {n}", "{n} selected")).truncate())
                    .child(spacer())
                    .when(
                        self.active
                            .as_ref()
                            .is_some_and(|p| p.mode != Mode::Cluster),
                        |r| {
                            r.child(
                                btn("copy-many", tr("跨库复制"), false, cx, |s, w, c| {
                                    s.review_bulk(TaskKind::Copy, w, c)
                                })
                                .h(px(25.))
                                .px_2(),
                            )
                        },
                    )
                    .child(
                        btn("copy-remote", tr("跨实例"), false, cx, |s, w, c| {
                            s.copy_to_instance(s.tools.selected.iter().cloned().collect(), w, c)
                        })
                        .h(px(25.))
                        .px_2(),
                    ),
            )
            .child(
                row()
                    .gap_1()
                    .when(n == 0, |r| r.opacity(0.5))
                    .child(compact(
                        "export",
                        "file-down",
                        tr("导出"),
                        BLUE,
                        cx,
                        |s, w, c| s.review_bulk(TaskKind::Export, w, c),
                    ))
                    .child(compact("mass-ttl", "timer", "TTL", FG, cx, |s, w, c| {
                        s.review_bulk(TaskKind::Ttl, w, c)
                    }))
                    .child(compact(
                        "mass-del",
                        "trash",
                        tr("删除"),
                        RED,
                        cx,
                        |s, w, c| s.review_bulk(TaskKind::Delete, w, c),
                    )),
            )
    }
    fn filters_card(&self, f: &FilterForm, cx: &mut Cx) -> Div {
        let mut kinds = row().gap_1().flex_wrap();
        for kind in std::iter::once("").chain(TYPES) {
            let (title, color) = if kind.is_empty() {
                (tr("全部类型"), BLUE)
            } else {
                type_style(kind)
            };
            let on = if kind.is_empty() {
                f.kinds.is_empty()
            } else {
                f.kinds.iter().any(|t| t == kind)
            };
            kinds = kinds.child(
                clickable(format!("kind-{kind}"), cx, move |s, _, _| {
                    if let Some(Sheet::Filters(f)) = &mut s.tools.sheet {
                        if kind.is_empty() {
                            f.kinds.clear();
                        } else if f.kinds.iter().any(|v| v == kind) {
                            f.kinds.retain(|v| v != kind);
                        } else {
                            f.kinds.push(kind.into());
                        }
                    }
                })
                .px_2()
                .h(px(27.))
                .rounded_md()
                .border_1()
                .text_size(px(11.))
                .gap_1()
                .border_color(palette::rgb(if on { color } else { LINE }))
                .text_color(palette::rgb(if on { color } else { MUTED }))
                .when(on, |r| r.bg(rgba((color << 8) | 0x17)))
                .hover(|r| r.bg(palette::rgb(HOVER)))
                .child(title),
            );
        }
        let mut times = segments();
        let timed = matches!(f.expiration, ExpirationFilter::Timed { .. });
        for (idx, title) in [tr("全部"), tr("永久"), tr("有过期时间")]
            .into_iter()
            .enumerate()
        {
            let on = match idx {
                0 => f.expiration == ExpirationFilter::Any,
                1 => f.expiration == ExpirationFilter::Permanent,
                _ => timed,
            };
            times = times.child(
                segment(title, title, on, cx, move |s, _, _| {
                    if let Some(Sheet::Filters(f)) = &mut s.tools.sheet {
                        f.expiration = match idx {
                            0 => ExpirationFilter::Any,
                            1 => ExpirationFilter::Permanent,
                            _ => ExpirationFilter::Timed {
                                min: None,
                                max: None,
                            },
                        };
                        s.tools.error = None;
                    }
                })
                .flex_1(),
            );
        }
        col()
            .gap_3()
            .child(label(tr("Key 匹配模式")))
            .child(
                Input::new(&f.pattern)
                    .prefix(glyph("search", 14., MUTED))
                    .cleanable(true),
            )
            .child(
                row()
                    .gap_2()
                    .child(label(tr("数据类型")))
                    .child(muted(tr("可多选"))),
            )
            .child(kinds)
            .child(label(tr("过期时间")))
            .child(times)
            .when(timed, |r| {
                r.child(
                    row()
                        .gap_2()
                        .child(div().flex_1().child(Input::new(&f.min)))
                        .child(muted(tr("至")))
                        .child(div().flex_1().child(Input::new(&f.max)))
                        .child(muted(tr("秒"))),
                )
            })
            .child(muted(if timed {
                tr("按扫描时的剩余秒数匹配，含上下限。留空表示不限制该端。")
            } else {
                tr("条件会应用于每一批扫描结果，重新筛选会清空勾选。")
            }))
            .child(
                row()
                    .gap_2()
                    .child(btn(
                        "reset-filters",
                        tr("清除条件"),
                        false,
                        cx,
                        |s, w, c| s.apply_filters(true, w, c),
                    ))
                    .child(spacer())
                    .child(self.dismiss_button(tr("取消"), cx))
                    .child(btn(
                        "apply-filters",
                        tr("应用筛选"),
                        true,
                        cx,
                        |s, w, c| s.apply_filters(false, w, c),
                    )),
            )
    }
    fn dismiss_button(&self, title: &'static str, cx: &mut Cx) -> Stateful<Div> {
        btn("sheet-dismiss", title, false, cx, |s, w, c| {
            s.dismiss_sheet(w, c)
        })
    }
    fn review_card(&self, r: &Review, cx: &mut Cx) -> Div {
        let count = r.count();
        let (verb, tip) = match r.kind {
            TaskKind::CheckCopy | TaskKind::Transfer => unreachable!("{}", tr("独立预览")),
            TaskKind::Copy => (
                tr("确认复制"),
                tr("保留原名与 TTL，不含本地草稿。目标库已有同名 Key 时跳过。"),
            ),
            TaskKind::Delete => (
                tr("确认删除"),
                tr("将永久删除下列 Key，无法撤销。操作按 Key 逐项执行。"),
            ),
            TaskKind::Export => (
                tr("选择保存位置"),
                tr("备份包含服务器原始值和过期时间，未加密。请妥善保管。"),
            ),
            TaskKind::Import => (
                tr("确认导入"),
                tr("仅导入可信备份。同名或已过期的 Key 会跳过，过期时间保持不变。"),
            ),
            TaskKind::Ttl => (
                tr("应用 TTL"),
                tr("将替换下列 Key 的过期时间，保留现有值和编辑草稿。"),
            ),
        };
        let danger = r.kind == TaskKind::Delete;
        let mut card = col().gap_3();
        if r.kind == TaskKind::Copy {
            card = card.child(
                row().gap_3().child(label(tr("复制到同一实例"))).child(
                    div()
                        .flex_1()
                        .child(Input::new(&r.field).prefix(muted("DB"))),
                ),
            );
        }
        if let Some((_, path)) = &r.archive {
            let full = path.display().to_string();
            let name = path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            card = card
                .child(
                    row()
                        .id("archive-path")
                        .gap_2()
                        .child(glyph("file-check", 14., MUTED))
                        .child(muted(name).truncate())
                        .tooltip(move |w, c| Tooltip::new(full.clone()).build(w, c)),
                )
                .child(label(tr("目标 Key 前缀")))
                .child(Input::new(&r.field).font_family(MONO).cleanable(true));
        }
        let rows = uniform_list(
            "batch-preview",
            count,
            cx.processor(|s, range: std::ops::Range<usize>, _, c| {
                let Some(Sheet::Review(r)) = &s.tools.sheet else {
                    return vec![];
                };
                let prefix = if r.archive.is_some() {
                    val(&r.field, c)
                } else {
                    String::new()
                };
                range
                    .map(|i| {
                        let (key, kind) = if let Some((a, _)) = &r.archive {
                            let (name, kind) = a.entry(i);
                            let mut k = prefix.as_bytes().to_vec();
                            k.extend(name);
                            (k, kind)
                        } else {
                            let item = &r.targets[i];
                            (item.key.clone(), item.kind.as_str())
                        };
                        let name = display_key(&key);
                        row()
                            .id(("preview", i))
                            .px_2()
                            .h(px(29.))
                            .gap_2()
                            .child(type_badge(kind))
                            .child(mono(name.clone()).flex_1().text_size(px(12.)).truncate())
                            .tooltip(move |w, c| Tooltip::new(name.clone()).build(w, c))
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .w_full()
        .h(px(29. * count.min(5) as f32));
        card = card
            .child(
                row()
                    .gap_2()
                    .child(label(tf!(
                        "目标范围 · {count} 个 Key",
                        "Scope · {count} keys"
                    )))
                    .when(self.next.is_some() && r.kind != TaskKind::Import, |r| {
                        r.child(muted(tr("仅已加载并勾选的项")))
                    }),
            )
            .child(
                div()
                    .rounded_md()
                    .bg(palette::rgb(CODE))
                    .overflow_hidden()
                    .child(rows),
            );
        if r.kind == TaskKind::Ttl {
            let mut presets = segments();
            let current = val(&r.field, cx);
            for (title, seconds) in [
                (tr("永久"), ""),
                (tr("5 分钟"), "300"),
                (tr("1 小时"), "3600"),
                (tr("1 天"), "86400"),
                (tr("7 天"), "604800"),
            ] {
                let on = if seconds.is_empty() {
                    r.permanent
                } else {
                    !r.permanent && current == seconds
                };
                presets = presets.child(
                    segment(title, title, on, cx, move |s, w, c| {
                        if let Some(Sheet::Review(r)) = &mut s.tools.sheet {
                            r.permanent = seconds.is_empty();
                            if !r.permanent {
                                set(&r.field, seconds, w, c);
                            } else {
                                w.focus(&s.focus, c);
                            }
                            s.tools.error = None;
                        }
                    })
                    .flex_1(),
                );
            }
            card = card.child(presets).when(!r.permanent, |line| {
                line.child(
                    row()
                        .gap_2()
                        .child(div().flex_1().child(Input::new(&r.field)))
                        .child(muted(tr("秒"))),
                )
            });
        }
        card.child(help(tip, if danger { RED } else { AMBER }))
            .child(
                row()
                    .gap_2()
                    .justify_end()
                    .child(self.dismiss_button(tr("取消"), cx))
                    .child(button(
                        "batch-submit",
                        verb,
                        if danger {
                            ButtonStyle::Danger
                        } else {
                            ButtonStyle::Primary
                        },
                        cx,
                        |s, w, c| s.confirm_bulk(w, c),
                    )),
            )
    }
    fn results_card(&self, r: &Results, cx: &mut Cx) -> Div {
        let remaining = r.total - r.ok - r.skipped - r.failed;
        let mut card = col().gap_3().child(
            row()
                .gap_2()
                .child(badge(tf!("成功  {}", "OK  {}", r.ok), GREEN))
                .child(badge(tf!("跳过  {}", "Skipped  {}", r.skipped), AMBER))
                .child(badge(tf!("失败  {}", "Failed  {}", r.failed), RED))
                .when(remaining > 0, |row| {
                    row.child(badge(
                        tf!("未执行  {remaining}", "Pending  {remaining}"),
                        MUTED,
                    ))
                }),
        );
        if let Some(path) = &r.file {
            card = card.child(muted(tf!("已保存到 {}", "Saved to {}", path.display())));
        }
        if !r.issues.is_empty() {
            let list =
                uniform_list(
                    "batch-issues",
                    r.issues.len(),
                    cx.processor(|s, range: std::ops::Range<usize>, _, _| {
                        let Some(Sheet::Done(r)) = &s.tools.sheet else {
                            return vec![];
                        };
                        range
                            .map(|i| {
                                let (key, msg, failed) = &r.issues[i];
                                let text = msg.clone();
                                col()
                                    .id(("issue", i))
                                    .px_2()
                                    .h(px(50.))
                                    .justify_center()
                                    .child(mono(display_key(key)).truncate().text_size(px(12.)))
                                    .child(muted(preview(msg, 180)).truncate().text_color(
                                        palette::rgb(if *failed { RED } else { AMBER }),
                                    ))
                                    .tooltip(move |w, c| Tooltip::new(text.clone()).build(w, c))
                            })
                            .collect::<Vec<_>>()
                    }),
                )
                .w_full()
                .h(px(50. * r.issues.len().min(5) as f32));
            card = card.child(
                div()
                    .bg(palette::rgb(CODE))
                    .rounded_md()
                    .overflow_hidden()
                    .child(list),
            );
        }
        card.child(
            row()
                .justify_end()
                .child(self.dismiss_button(tr("完成"), cx)),
        )
    }
    pub(super) fn data_sheet(&self, sheet: &Sheet, cx: &mut Cx) -> Div {
        let (icon, title, color) = match sheet {
            Sheet::Destination(_) => ("copy-plus", tr("跨实例复制").into(), BLUE),
            Sheet::Ready(..) => ("shield-check", tr("核对复制清单").into(), BLUE),
            Sheet::Filters(_) => ("funnel", tr("高级筛选").into(), BLUE),
            Sheet::Review(r) => (
                match r.kind {
                    TaskKind::Delete => "trash",
                    TaskKind::Ttl => "timer",
                    TaskKind::Export => "file-down",
                    TaskKind::Import => "file-up",
                    TaskKind::Copy | TaskKind::CheckCopy | TaskKind::Transfer => "copy-plus",
                },
                r.kind.title().to_owned(),
                if r.kind == TaskKind::Delete {
                    RED
                } else {
                    BLUE
                },
            ),
            Sheet::Loading => ("hourglass", tr("正在校验备份").into(), BLUE),
            Sheet::Working(kind, ..) => ("hourglass", kind.title().into(), BLUE),
            Sheet::Done(r) => ("clipboard-list", tf!("{}结果", "{} results", r.title), BLUE),
            Sheet::Failed(_) => ("triangle-alert", tr("操作未完成").into(), AMBER),
        };
        let body = match sheet {
            Sheet::Destination(f) => self.destination_card(f, cx),
            Sheet::Ready(plan, unlock) => self.ready_card(plan, *unlock, cx),
            Sheet::Filters(f) => self.filters_card(f, cx),
            Sheet::Review(r) => self.review_card(r, cx),
            Sheet::Loading => muted(tr("检查备份格式、Key 名称和内容编码…")),
            Sheet::Working(_, total, p, _) => {
                let current = p.processed();
                col()
                    .gap_3()
                    .child(muted(tf!(
                        "已处理 {current} / {total} 个 Key",
                        "Processed {current} / {total} keys"
                    )))
                    .child(
                        div().h(px(5.)).bg(palette::rgb(CTRL)).rounded_full().child(
                            div()
                                .h_full()
                                .w(relative(current as f32 / *total as f32))
                                .bg(palette::rgb(BLUE))
                                .rounded_full(),
                        ),
                    )
                    .child(row().justify_end().child(btn(
                        "stop-bulk",
                        if p.cancelled() {
                            tr("正在停止…")
                        } else {
                            tr("停止后续操作")
                        },
                        false,
                        cx,
                        |s, _, _| {
                            if let Some(Sheet::Working(_, _, p, _)) = &s.tools.sheet {
                                p.cancel();
                            }
                        },
                    )))
            }
            Sheet::Done(r) => self.results_card(r, cx),
            Sheet::Failed(e) => col().gap_3().child(help(preview(e, 230), AMBER)).child(
                row()
                    .justify_end()
                    .child(self.dismiss_button(tr("关闭"), cx)),
            ),
        };
        col()
            .absolute()
            .inset_0()
            .justify_center()
            .items_center()
            .bg(rgba(0x060a12b0))
            .occlude()
            .child(
                col()
                    .w(px(
                        if matches!(sheet, Sheet::Ready(..) | Sheet::Destination(_)) {
                            568.
                        } else {
                            512.
                        },
                    ))
                    .bg(palette::rgb(PANEL))
                    .rounded_xl()
                    .shadow_xl()
                    .border_1()
                    .border_color(palette::rgb(LINE))
                    .gap_3()
                    .p_5()
                    .child(
                        row()
                            .gap_2()
                            .child(glyph(icon, 18., color))
                            .child(heading(title))
                            .child(spacer())
                            .when_some(self.active.as_ref(), |r, p| {
                                r.child(muted(format!("{}  /  DB {}", p.name, p.db)).truncate())
                            }),
                    )
                    .when_some(self.tools.error.as_ref(), |r, e| {
                        r.child(help(preview(e, 130), RED))
                    })
                    .child(body),
            )
    }
}
