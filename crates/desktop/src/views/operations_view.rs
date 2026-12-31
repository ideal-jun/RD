use super::*;
use crate::operations::Page as OpsPage;
use desk_core::i18n::tr;
use desk_core::tf;
use desk_redis_client::{Peer, Survey};
mod clients;
mod memory;

pub(super) fn bytes(n: u64) -> String {
    let mut v = n as f64;
    for unit in ["B", "KiB", "MiB", "GiB", "TiB", "PiB"] {
        if v < 1024. || unit == "PiB" {
            return if unit == "B" {
                format!("{n} B")
            } else {
                format!("{v:.2} {unit}")
            };
        }
        v /= 1024.;
    }
    unreachable!()
}
fn optional(n: Option<u64>) -> String {
    n.map_or_else(|| "—".to_owned(), bytes)
}
pub(super) fn elapsed(seconds: Option<u64>) -> String {
    match seconds {
        None => "—".into(),
        Some(n @ 0..=59) => tf!("{n} 秒", "{n} s"),
        Some(n @ 60..=3599) => format!("{}m{:02}s", n / 60, n % 60),
        Some(n @ 3600..=86399) => format!("{}h{:02}m", n / 3600, n / 60 % 60),
        Some(n) => format!("{}d{:02}h", n / 86400, n / 3600 % 24),
    }
}
pub(super) fn frame() -> Div {
    col()
        .bg(palette::rgb(PANEL))
        .rounded(px(9.))
        .border_1()
        .border_color(palette::rgb(EDGE))
        .overflow_hidden()
}
pub(super) fn metric(title: &str, value: impl Into<String>, tint: u32) -> Div {
    col()
        .flex_1()
        .gap_1()
        .child(muted(title).text_size(px(11.)).truncate())
        .child(
            heading(value)
                .text_size(px(18.))
                .text_color(palette::rgb(tint))
                .truncate(),
        )
}
pub(super) fn strip() -> Div {
    row()
        .h(px(73.))
        .flex_shrink_0()
        .px_4()
        .gap_3()
        .rounded(px(9.))
        .bg(palette::rgb(PANEL))
        .border_1()
        .border_color(palette::rgb(EDGE))
}
fn column(t: &str, width: f32) -> Div {
    muted(t).w(px(width)).flex_shrink_0().text_size(px(11.))
}
fn cell(text: impl Into<String>, width: f32) -> Div {
    mono(text)
        .text_size(px(12.))
        .w(px(width))
        .flex_shrink_0()
        .truncate()
}
fn bar(fraction: f32, color: u32) -> Div {
    div()
        .w_full()
        .h(px(6.))
        .rounded_full()
        .bg(palette::rgb(CTRL))
        .child(
            div()
                .w(relative(fraction.clamp(0., 1.)))
                .h_full()
                .rounded_full()
                .bg(palette::rgb(color)),
        )
}
pub(super) fn table_header() -> Div {
    row()
        .flex_shrink_0()
        .px_3()
        .gap_2()
        .h(px(34.))
        .bg(palette::rgb(CTRL))
}
pub(super) fn notice(text: String) -> Stateful<Div> {
    row()
        .id("ops-warning")
        .h(px(25.))
        .gap_2()
        .flex_shrink_0()
        .child(glyph("circle-alert", 14., AMBER))
        .child(
            muted(preview(&text, 160))
                .text_color(palette::rgb(AMBER))
                .truncate(),
        )
        .tooltip(move |w, c| Tooltip::new(preview(&text, 600)).build(w, c))
}
pub(super) fn empty(icon: &str, title: &str, description: &str) -> Div {
    col()
        .flex_1()
        .items_center()
        .justify_center()
        .gap_2()
        .child(
            row()
                .size(px(48.))
                .rounded(px(14.))
                .mb_1()
                .bg(palette::rgb(SELECT))
                .justify_center()
                .child(glyph(icon, 24., BLUE)),
        )
        .child(label(title).text_size(px(15.)))
        .child(muted(description))
}
fn field(title: &str, f: &Field) -> Div {
    col()
        .gap_1()
        .child(muted(title).text_size(px(11.)))
        .child(Input::new(f).h(px(30.)).text_size(px(12.)))
}
impl Desk {
    pub(super) fn operations_view(&self, c: &mut Cx) -> Div {
        let mut tabs = segments();
        for (page, title, icon) in [
            (OpsPage::Large, tr("大 Key 检测"), "scan-search"),
            (OpsPage::Memory, tr("内存分析"), "memory-stick"),
            (OpsPage::Clients, tr("客户端管理"), "users-round"),
        ] {
            let selected = self.ops.page == page;
            let color = if selected { BLUE } else { MUTED };
            tabs = tabs.child(
                clickable(title, c, move |s, w, c| s.open_ops(page, w, c))
                    .h(px(29.))
                    .gap(px(6.))
                    .px_3()
                    .rounded(px(5.))
                    .when(selected, |r| r.bg(palette::rgb(SELECT)))
                    .when(!selected, |r| r.hover(|r| r.bg(palette::rgb(HOVER))))
                    .child(glyph(icon, 14., color))
                    .child(
                        label(title)
                            .text_color(palette::rgb(color))
                            .text_size(px(12.)),
                    )
                    .when(
                        page == OpsPage::Large && self.analysis.progress.is_some(),
                        |r| r.child(dot(GREEN)),
                    ),
            );
        }
        let body = col().size_full().p(px(19.)).gap(px(12.)).child(
            row()
                .justify_between()
                .flex_shrink_0()
                .child(heading(tr("运维分析")))
                .child(tabs),
        );
        match self.ops.page {
            OpsPage::Large => self.large_view(body, c),
            OpsPage::Memory => self.memory_view(body, c),
            OpsPage::Clients => self.clients_view(body, c),
        }
    }
    fn large_view(&self, mut body: Div, c: &mut Cx) -> Div {
        let state = &self.analysis;
        let run = state.progress.as_ref();
        let action = if let Some(progress) = run {
            btn("stop-survey", "", false, c, |s, _, c| s.survey(c))
                .text_color(palette::rgb(AMBER))
                .child(glyph("circle-stop", 14., AMBER))
                .child(if progress.stopped() {
                    tr("停止中…")
                } else {
                    tr("停止检测")
                })
        } else {
            btn("start-survey", "", true, c, |s, w, c| {
                w.focus(&s.focus, c);
                s.survey(c)
            })
            .child(glyph("scan-search", 14., 0xffffff))
            .child(if state.report.is_some() {
                tr("重新检测")
            } else {
                tr("开始检测")
            })
        };
        body=body.child(frame().p_3().gap_2().flex_shrink_0()
            .child(row().gap_3().items_end()
                .child(field(tr("Key 模式"),&state.pattern).flex_1())
                .child(field(tr("内存阈值 (KiB)"),&state.min_kib).w(px(93.)))
                .child(field(tr("元素数阈值"),&state.members).w(px(92.)))
                .child(field(tr("扫描上限"),&state.limit).w(px(92.)))
                .child(action.h(px(30.))))
            .child(muted(tr("达到任一阈值即标记，填 0 可关闭该项。最多检测 10 万个 Key，集合内存按 5 个样本估算。")).text_size(px(11.))));
        if !state.scan_error.is_empty() {
            body = body.child(notice(state.scan_error.clone()));
        }
        if let (Some(progress), Some(o)) = (run, &state.running_options) {
            return body.child(frame().flex_1().justify_center().px_8().gap_3()
                .child(row().gap_2().child(glyph("scan-line",18.,BLUE)).child(label(tr("分批检测中")))
                    .child(mono(preview(&o.pattern,36)).text_color(palette::rgb(BLUE)).truncate()))
                .child(bar(progress.scanned() as f32/o.limit as f32,BLUE))
                .child(muted(tf!("已检查 {} 个 Key  /  上限 {}   ·   扫描 {} 轮   ·   可切换页面，停止后保留已完成的结果", "{} / {} keys   ·   {} rounds   ·   You can switch pages. Stopping keeps partial results.",progress.scanned(),o.limit,progress.rounds()))));
        }
        let Some(report) = &state.report else {
            return body.child(frame().flex_1().child(empty(
                "database-search",
                tr("按内存和元素数量查找大 Key"),
                tr("只读取元数据。可先输入目录模式缩小范围，例如 order:*。"),
            )));
        };
        let max = report.rows.first().and_then(|s| s.memory);
        body = body.child(
            strip()
                .child(metric(
                    tr("已检查"),
                    tf!("{} 个", "{} items", report.scanned),
                    FG,
                ))
                .child(metric(
                    tr("大 Key"),
                    report.hits.to_string(),
                    if report.hits > 0 { AMBER } else { FG },
                ))
                .child(metric(
                    tr("已测内存合计"),
                    optional((report.measured > 0).then_some(report.bytes)),
                    BLUE,
                ))
                .child(metric(tr("单 Key 最大"), optional(max), GREEN))
                .child(tool(
                    "goto-memory",
                    "chart-pie",
                    tr("查看内存分布"),
                    BLUE,
                    c,
                    |s, w, c| s.open_ops(OpsPage::Memory, w, c),
                )),
        );
        if !report.warnings.is_empty() && state.scan_error.is_empty() {
            body = body.child(notice(report.warnings.join(" · ")));
        }
        let status = report.partial.unwrap_or(tr("检测完成"));
        let opts = &report.options;
        let scope = tf!(
            "本次检测 · 模式 {}  /  内存 {} KiB  /  元素数 {}  /  上限 {}  /  扫描 {} 轮",
            "Scan · Pattern {} / {} KiB / {} items / Limit {} / {} rounds",
            preview(&opts.pattern, 60),
            opts.min_bytes / 1024,
            opts.min_members,
            opts.limit,
            report.rounds
        );
        let subtitle = tf!(
            "DB {}  ·  {}  ·  {}  ·  {}  ·  跳过 {} 个",
            "DB {}  ·  {}  ·  {}  ·  {}  ·  {} skipped",
            self.active.as_ref().map_or(0, |p| p.db),
            state.scanned_at,
            status,
            preview(&report.options.pattern, 28),
            report.skipped
        );
        let show = state.hits_only;
        let order = state.by_members;
        let tools = row()
            .gap_2()
            .flex_shrink_0()
            .child(label(tr("检测结果")))
            .child(
                muted(subtitle)
                    .text_size(px(11.))
                    .truncate()
                    .flex_1()
                    .id("survey-scope")
                    .tooltip(move |w, c| Tooltip::new(scope.clone()).build(w, c)),
            )
            .child(
                clickable("hits-only", c, |s, _, _| {
                    s.analysis.hits_only = !s.analysis.hits_only;
                    s.analysis.rank()
                })
                .gap_1()
                .child(glyph(
                    if show { "square-check" } else { "square" },
                    14.,
                    if show { BLUE } else { MUTED },
                ))
                .child(muted(tr("只看命中"))),
            )
            .child(
                segments()
                    .child(segment(
                        "rank-bytes",
                        tr("内存 ↓"),
                        !order,
                        c,
                        |s, _, _| {
                            s.analysis.by_members = false;
                            s.analysis.rank()
                        },
                    ))
                    .child(segment(
                        "rank-count",
                        tr("元素 ↓"),
                        order,
                        c,
                        |s, _, _| {
                            s.analysis.by_members = true;
                            s.analysis.rank()
                        },
                    )),
            );
        body = body.child(tools);
        let mut table = frame().flex_1().child(
            table_header()
                .child(column(tr("类型"), 54.))
                .child(muted(tr("Key / 来源节点")).flex_1().text_size(px(11.)))
                .child(column(tr("估算内存"), 107.).text_right())
                .child(column(tr("长度 / 元素"), 99.).text_right())
                .child(column(tr("采样时 TTL"), 76.).text_right())
                .child(div().w(px(22.))),
        );
        if state.ranked.is_empty() {
            table = table.child(empty(
                "scan-search",
                if show {
                    tr("没有命中阈值的 Key")
                } else {
                    tr("暂无可显示的 Key")
                },
                tr("请检查模式、阈值和当前用户的读取权限。"),
            ));
        } else {
            let list = uniform_list(
                ("survey-results", self.uid as usize),
                state.ranked.len(),
                c.processor(|s, range: std::ops::Range<usize>, _, c| {
                    range.map(|i| s.sample_row(i, c)).collect::<Vec<_>>()
                }),
            )
            .track_scroll(&state.key_scroll)
            .flex_1()
            .w_full();
            table = table.child(list);
        }
        body.child(table)
    }
    fn sample_row(&self, i: usize, c: &mut Cx) -> Stateful<Div> {
        let report = self.analysis.report.as_ref().expect("survey results");
        let sample = &report.rows[self.analysis.ranked[i]];
        let key = sample.key.clone();
        let name = navigation::display_key(&key);
        let ttl = match sample.ttl {
            Some(-1) => tr("永久").into(),
            other => elapsed(other.and_then(|n| u64::try_from(n).ok())),
        };
        let length = if sample.kind == "string" {
            optional(sample.length)
        } else {
            sample.length.map_or_else(|| "—".into(), |n| n.to_string())
        };
        let hit = sample.exceeds(&report.options);
        let by_size = report.options.min_bytes > 0
            && sample.memory.is_some_and(|v| v >= report.options.min_bytes);
        let by_count = report.options.min_members > 0
            && sample
                .members()
                .is_some_and(|v| v >= report.options.min_members);
        let details = tf!(
            "{}   ·   {}   ·   {}\n点击打开 Key",
            "{}   ·   {}   ·   {}\nClick to open key",
            name,
            sample.node,
            sample
                .memory
                .map_or_else(|| tr("内存不可用").into(), |n| format!("{n} B"))
        );
        clickable(format!("open-sample-{i}"), c, move |s, w, c| {
            s.tab = Tab::Data;
            s.shelf.section = library::Section::Keys;
            s.intent(Intent::Key(key.to_vec()), w, c);
        })
        .h(px(49.))
        .w_full()
        .px_3()
        .gap_2()
        .border_b_1()
        .border_color(palette::rgb(EDGE))
        .hover(|r| r.bg(palette::rgb(HOVER)))
        .child(type_badge(&sample.kind).w(px(54.)))
        .child(
            col()
                .flex_1()
                .gap(px(2.))
                .child(
                    row()
                        .gap_1()
                        .child(mono(name).truncate().text_size(px(12.)))
                        .when(hit, |r| r.child(badge(tr("大 Key"), AMBER))),
                )
                .child(muted(&sample.node).text_size(px(10.)).truncate()),
        )
        .child(
            cell(optional(sample.memory), 107.)
                .text_right()
                .text_color(palette::rgb(if by_size { AMBER } else { BLUE })),
        )
        .child(
            cell(length, 99.)
                .text_right()
                .when(by_count, |r| r.text_color(palette::rgb(AMBER))),
        )
        .child(cell(ttl, 76.).text_right().text_color(palette::rgb(MUTED)))
        .child(
            row()
                .w(px(22.))
                .justify_end()
                .child(glyph("arrow-up-right", 14., MUTED)),
        )
        .tooltip(move |w, c| Tooltip::new(details.clone()).build(w, c))
    }
}
