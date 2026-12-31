use super::*;
use desk_core::i18n::tr;
use desk_core::tf;

fn stat(title: &str, value: String) -> Div {
    col()
        .flex_1()
        .gap_1()
        .child(muted(title).truncate().text_size(px(11.)))
        .child(mono(value).text_size(px(12.)).truncate())
}
fn node_card(m: &Metrics, history: &VecDeque<Metrics>) -> Div {
    let panel = frame().p_4().gap_3().flex_shrink_0();
    let mut title = row()
        .gap_2()
        .child(glyph("server", 15., MUTED))
        .child(mono(&m.node).text_size(px(12.)).truncate());
    if !m.error.is_empty() {
        return panel.child(title).child(
            muted(tf!("INFO 不可用 · {}", "INFO unavailable · {}", m.error))
                .text_color(palette::rgb(AMBER)),
        );
    }
    let ratio = m
        .max_memory
        .filter(|&max| max > 0)
        .map(|max| m.memory as f32 / max as f32);
    let color = match ratio {
        Some(r) if r >= 0.9 => RED,
        Some(r) if r >= 0.75 => AMBER,
        _ => BLUE,
    };
    let capacity = match m.max_memory {
        Some(0) => tr("未设上限").into(),
        n => optional(n),
    };
    title = title
        .child(spacer())
        .child(muted(tr("淘汰策略")))
        .child(badge(
            if m.policy.is_empty() {
                tr("未知")
            } else {
                &m.policy
            },
            BLUE,
        ))
        .child(
            muted(tf!(
                "累计淘汰 {} 个",
                "{} evicted",
                m.evicted.map_or_else(|| "—".into(), |n| n.to_string())
            ))
            .text_size(px(11.)),
        );
    let mut summary = col().flex_1().gap_2().child(
        row()
            .items_end()
            .gap_2()
            .child(
                heading(bytes(m.memory))
                    .text_color(palette::rgb(color))
                    .text_size(px(22.)),
            )
            .child(muted(format!("/  {capacity}")).mb(px(2.)))
            .child(spacer())
            .when_some(ratio, |r, v| {
                r.child(label(format!("{:.1}%", v * 100.)).text_color(palette::rgb(color)))
            }),
    );
    if let Some(v) = ratio {
        summary = summary.child(bar(v, color));
    }
    let chart = col()
        .w(relative(0.34))
        .gap_1()
        .child(super::super::tools::trend(
            history
                .iter()
                .filter(|m| m.error.is_empty())
                .map(|m| m.memory)
                .collect(),
            GREEN,
            31.,
        ))
        .child(
            muted(tf!(
                "已用内存 · 最近 {} 次采样",
                "Used memory · Last {} samples",
                history.len()
            ))
            .text_size(px(10.))
            .text_right(),
        );
    panel
        .child(title)
        .child(row().gap_5().child(summary).child(chart))
        .child(
            row()
                .pt_3()
                .gap_2()
                .border_t_1()
                .border_color(palette::rgb(EDGE))
                .child(stat(tr("数据集"), optional(m.dataset)))
                .child(stat(tr("管理开销"), optional(m.overhead)))
                .child(stat(tr("常驻内存 RSS"), optional(m.rss)))
                .child(stat(tr("历史峰值"), optional(m.peak)))
                .child(stat(
                    tr("碎片率"),
                    m.fragmentation
                        .map_or_else(|| "—".into(), |n| format!("{n:.2}×")),
                )),
        )
}
fn distribution(report: &Survey, group: usize) -> Div {
    let mut rows = col().flex_shrink_0().gap_3();
    if report.measured == 0 {
        return rows.child(muted(tr(
            "没有可用的内存样本，请检查匹配范围和 MEMORY USAGE 权限。",
        )));
    }
    for (i, (name, b)) in report.groups[group].iter().enumerate() {
        let share = b.bytes as f64 / report.bytes.max(1) as f64;
        let color = [BLUE, GREEN, AMBER, 0xc3a6ff, 0x6dd5e9][i % 5];
        let title = preview(name, 100);
        rows = rows.child(
            row()
                .gap_3()
                .child(
                    row()
                        .id(("group-name", i))
                        .w(px(127.))
                        .gap_2()
                        .child(dot(color))
                        .child(mono(&title).text_size(px(12.)).truncate())
                        .tooltip(move |w, c| Tooltip::new(title.clone()).build(w, c)),
                )
                .child(div().flex_1().child(bar(share as f32, color)))
                .child(
                    cell(tf!("{} 个", "{} items", b.keys), 74.)
                        .text_right()
                        .text_color(palette::rgb(MUTED)),
                )
                .child(cell(bytes(b.bytes), 97.).text_right())
                .child(
                    cell(
                        if b.bytes > 0 && share < 0.001 {
                            "<0.1%".into()
                        } else {
                            format!("{:.1}%", share * 100.)
                        },
                        62.,
                    )
                    .text_right()
                    .text_color(palette::rgb(color)),
                ),
        );
    }
    rows
}
impl Desk {
    pub(super) fn memory_view(&self, body: Div, c: &mut Cx) -> Div {
        let state = &self.analysis;
        let mut scroll = col()
            .id(("memory-panel", self.uid as usize))
            .flex_1()
            .gap_3()
            .overflow_y_scroll();
        let mut nodes = self.history.keys().collect::<Vec<_>>();
        nodes.sort();
        let header = row()
            .gap_2()
            .flex_shrink_0()
            .child(label(tr("实例内存")))
            .child(muted(tr("节点全部 DB · 每 3 秒采样")).text_size(px(11.)))
            .child(spacer())
            .child(tool(
                "refresh-memory",
                "refresh-cw",
                tr("刷新节点内存"),
                MUTED,
                c,
                |s, _, _| {
                    if s.busy == 0 {
                        s.send(Req::Tick(None));
                    }
                },
            ));
        scroll = scroll.child(header);
        if !self.warning.is_empty() {
            scroll = scroll.child(notice(self.warning.clone()));
        }
        if nodes.is_empty() {
            scroll = scroll.child(muted(tr("正在获取节点指标…")));
        }
        for node in nodes {
            let h = &self.history[node];
            if let Some(m) = h.back() {
                scroll = scroll.child(node_card(m, h));
            }
        }
        let mut tabs = segments();
        for (i, name) in [tr("类型"), tr("目录"), "TTL", tr("节点")]
            .into_iter()
            .enumerate()
        {
            tabs = tabs.child(segment(name, name, state.group == i, c, move |s, _, _| {
                s.analysis.group = i
            }));
        }
        let header = row()
            .gap_2()
            .child(glyph("chart-bar", 16., BLUE))
            .child(label(tr("Key 内存分布")))
            .child(spacer())
            .child(tabs)
            .child(tool(
                "return-survey",
                "scan-search",
                tr("进入大 Key 检测"),
                BLUE,
                c,
                |s, w, c| s.open_ops(OpsPage::Large, w, c),
            ));
        let mut section = frame().p_4().gap_3().flex_shrink_0().child(header);
        if let Some(report) = &state.report {
            section = section
                .child(
                    muted(tf!(
                        "{}  ·  {}  ·  DB {}  ·  {}  ·  已测 {} / {} 个 Key  ·  合计 {}",
                        "{}  ·  {}  ·  DB {}  ·  {}  ·  {} / {} measured  ·  Total {}",
                        state.scanned_at,
                        report.partial.unwrap_or(tr("检测完成")),
                        self.active.as_ref().map_or(0, |p| p.db),
                        preview(&report.options.pattern, 20),
                        report.measured,
                        report.scanned,
                        optional((report.measured > 0).then_some(report.bytes))
                    ))
                    .text_size(px(11.)),
                )
                .child(distribution(report, state.group))
                .child(
                    muted(tr(
                        "占比按本次检测中可测的 Key 估算，未计入实例管理开销。目录按首个冒号分组。",
                    ))
                    .text_size(px(11.)),
                );
        } else {
            let running = state.progress.is_some();
            section = section.child(
                row()
                    .gap_3()
                    .py_3()
                    .child(
                        muted(if running {
                            tr("检测进行中，完成后会自动显示分布。")
                        } else {
                            tr("先运行一次大 Key 检测，即可查看当前库的内存分布。")
                        })
                        .flex_1(),
                    )
                    .child(btn(
                        "go-scan",
                        if running {
                            tr("查看进度")
                        } else {
                            tr("前往检测")
                        },
                        true,
                        c,
                        |s, w, c| s.open_ops(OpsPage::Large, w, c),
                    )),
            );
        }
        body.child(scroll.child(section))
    }
}
