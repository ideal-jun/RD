//! A creation tab owns the drafts for each data type.
use super::views::*;
use super::*;
use crate::rows::Rows;
use desk_core::i18n::tr;
use desk_core::tf;

pub(super) struct NewKey {
    kind: &'static str,
    rebuilding: bool,
    name: Field,
    original_bytes: Option<Vec<u8>>,
    initial_prefix: String,
    ttl: Field,
    pub(super) tables: HashMap<&'static str, Rows>,
    value: Entity<EditorState>,
    json_mode: bool,
}

const PRESETS: [(&str, &str); 4] = [
    ("永久", ""),
    ("1 小时", "3600"),
    ("1 天", "86400"),
    ("7 天", "604800"),
];

fn directory_hint(key: &str) -> String {
    if key.is_empty() {
        return tr("用冒号分隔目录").into();
    }
    let Some((parent, _)) = key.rsplit_once(':') else {
        return tr("根目录").into();
    };
    parent
        .split(':')
        .map(|s| if s.is_empty() { tr("(空段)") } else { s })
        .collect::<Vec<_>>()
        .join(" / ")
}

pub(super) fn parse_ttl(text: &str) -> Result<Option<u64>> {
    if text.is_empty() {
        return Ok(None);
    }
    let seconds = text.parse::<u64>().context(tr("过期时间须为正整数秒"))?;
    ensure!(
        (1..=i32::MAX as u64).contains(&seconds),
        tr("秒数须在 1 到 2147483647 之间")
    );
    Ok(Some(seconds))
}

fn check_json(text: &str) -> Result<()> {
    crate::json::validate(text).map_err(anyhow::Error::msg)
}

// A single-line input cannot round-trip arbitrary Redis key bytes. The
// escaped representation is for display only, including the empty key.
fn recovery_name(key: &[u8]) -> (String, Option<Vec<u8>>) {
    match std::str::from_utf8(key) {
        Ok(name) if !name.is_empty() && !name.chars().any(char::is_control) => (name.into(), None),
        _ => (display_key(key), Some(key.to_vec())),
    }
}

impl NewKey {
    pub fn new(previous: Option<&Change>, w: &mut Window, cx: &mut Cx) -> Self {
        let kind = previous
            .and_then(|m| TYPES.into_iter().find(|&ty| ty == m.kind))
            .unwrap_or(TYPES[0]);
        let (name, original_bytes) = previous.map(|m| recovery_name(&m.key)).unwrap_or_default();
        let member = previous
            .filter(|_| matches!(kind, "hash" | "set" | "zset"))
            .map_or("", |m| match &m.action {
                Edit::Rename(new_name) => new_name.as_str(),
                _ => m.field.as_str(),
            });
        let text = previous.map_or("", |m| m.text.as_str());
        let mut form = Self {
            kind,
            rebuilding: previous.is_some(),
            initial_prefix: String::new(),
            name: input(&name, tr("例如 order:1046"), false, w, cx),
            original_bytes,
            ttl: input("", tr("自定义"), false, w, cx),
            tables: HashMap::new(),
            value: value_editor(w, cx),
            json_mode: false,
        };
        for field in [&form.name, &form.ttl] {
            cx.subscribe(field, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            })
            .detach();
        }
        if !matches!(kind, "string" | "json") {
            let table = match previous.map(|m| &m.action) {
                Some(Edit::AppendRows(rows, _)) => Rows::from_draft(kind, rows, w, cx),
                _ => Rows::new(kind, member, text, w, cx),
            };
            form.tables.insert(kind, table);
        } else if !text.is_empty() {
            form.value
                .update(cx, |e, c| e.set_value(text.to_owned(), w, c));
        }
        form.select_kind(kind, w, cx);
        if form.original_bytes.is_none() {
            form.name.update(cx, |f, c| f.focus(w, c));
        }
        form
    }

    pub fn prefill(&mut self, prefix: &str, w: &mut Window, cx: &mut Cx) {
        if !prefix.is_empty() {
            self.initial_prefix = prefix.to_owned();
            set(&self.name, prefix, w, cx);
            self.name.update(cx, |field, c| {
                field.set_selected_range(prefix.len()..prefix.len(), c)
            });
        }
    }
    pub fn name(&self, cx: &App) -> String {
        val(&self.name, cx)
    }
    fn select_kind(&mut self, kind: &'static str, w: &mut Window, cx: &mut Cx) {
        self.kind = kind;
        if !matches!(kind, "string" | "json") {
            self.tables
                .entry(kind)
                .or_insert_with(|| Rows::new(kind, "", "", w, cx));
            return;
        }
        let hint = if kind == "json" {
            tr("例如 {\"id\": 1046, \"status\": \"new\"}")
        } else {
            tr("输入内容，可留空")
        };
        self.value.update(cx, |e, c| e.set_placeholder(hint, w, c));
        self.highlight(kind == "json", cx);
    }

    fn highlight(&mut self, json: bool, cx: &mut Cx) {
        self.json_mode = json;
        self.value.update(cx, |e, c| {
            e.set_highlighter(if json { "json" } else { "plaintext" }, c)
        });
    }

    pub fn dirty(&self, cx: &App) -> bool {
        self.rebuilding
            || self.tables.values().any(|table| table.dirty(cx))
            || self.name(cx) != self.initial_prefix
            || self.ttl.read(cx).text().len() != 0
            || self.value.read(cx).text().len() != 0
    }

    fn problem(&self, cx: &App) -> Option<String> {
        if let Err(e) = parse_ttl(&val(&self.ttl, cx)) {
            return Some(e.to_string());
        }
        if let Some(table) = self.tables.get(self.kind) {
            return table.problem(cx);
        }
        if self.kind == "json" && self.value.read(cx).text().len() <= 65536 {
            return check_json(&self.value.read(cx).value())
                .err()
                .map(|e| e.to_string());
        }
        None
    }

    pub fn change(&self, cx: &App) -> Result<Change> {
        let key = val(&self.name, cx);
        ensure!(!key.is_empty(), tr("请输入 Key 名称"));
        let (action, text) = if let Some(table) = self.tables.get(self.kind) {
            (Edit::CreateRows(table.checked(cx)?), String::new())
        } else {
            let text = self.value.read(cx).value().to_string();
            if self.kind == "json" {
                check_json(&text)?;
            }
            (Edit::Create, text)
        };
        Ok(Change {
            action,
            key: self
                .original_bytes
                .clone()
                .unwrap_or_else(|| key.into_bytes()),
            kind: self.kind.to_owned(),
            field: String::new(),
            text,
            original: None,
            ttl: parse_ttl(&val(&self.ttl, cx))?,
        })
    }
}

fn group(name: &'static str, control: impl IntoElement) -> Div {
    col()
        .gap(px(7.))
        .flex_shrink_0()
        .child(label(name))
        .child(control)
}

impl NewKey {
    fn types(&self, compact: bool, cx: &mut Cx) -> Div {
        let bar = segments().w_full();
        group(
            tr("数据类型"),
            bar.children(TYPES.map(|kind| {
                let (title, icon) = match kind {
                    "hash" => ("Hash", "hash"),
                    "list" => ("List", "list"),
                    "set" => ("Set", "layers"),
                    "zset" => ("ZSet", "list-ordered"),
                    "stream" => ("Stream", "radio"),
                    "json" => ("JSON", "braces"),
                    _ => ("String", "type"),
                };
                let color = type_style(kind).1;
                let on = self.kind == kind;
                clickable(kind, cx, move |d, w, c| {
                    if let Some(form) = &mut d.page.new_key
                        && form.kind != kind
                    {
                        form.select_kind(kind, w, c);
                    }
                })
                .flex_1()
                .justify_center()
                .gap(px(6.))
                .h(px(31.))
                .rounded(px(5.))
                .text_size(px(12.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(palette::rgb(if on { color } else { 0xbac3d3 }))
                .when(on, |r| {
                    r.bg(rgba((color << 8) | 0x21))
                        .border_1()
                        .border_color(rgba((color << 8) | 0x52))
                })
                .when(!on, |r| r.hover(|r| r.bg(palette::rgb(HOVER))))
                .when(!compact, |r| {
                    r.child(glyph(icon, 14., if on { color } else { MUTED }))
                })
                .child(title)
            })),
        )
    }

    fn expiration(&self, readonly: bool, cx: &mut Cx) -> Div {
        let ttl = val(&self.ttl, cx);
        let presets = segments().children(PRESETS.map(|(title, seconds)| {
            segment(title, tr(title), seconds == ttl, cx, move |d, w, c| {
                if let Some(form) = &d.page.new_key {
                    set(&form.ttl, seconds, w, c);
                }
            })
            .h(px(27.))
            .px(px(11.))
        }));
        group(
            tr("过期时间 (TTL)"),
            row().gap_3().child(presets).child(
                div().flex_1().min_w_0().child(
                    Input::new(&self.ttl)
                        .readonly(readonly)
                        .min_h(px(35.))
                        .text_size(px(13.))
                        .prefix(glyph("timer", 14., MUTED))
                        .suffix(muted(tr("秒"))),
                ),
            ),
        )
    }

    fn initial_value(&self, readonly: bool, cx: &mut Cx) -> Div {
        if let Some(table) = self.tables.get(self.kind) {
            return table.view(readonly, cx);
        }
        let name = if self.kind == "json" {
            tr("JSON 文档")
        } else {
            tr("值")
        };
        let mut bar = row()
            .h(px(43.))
            .px_3()
            .gap_2()
            .flex_shrink_0()
            .bg(palette::rgb(PANEL))
            .border_b_1()
            .border_color(palette::rgb(EDGE))
            .child(label(name))
            .child(muted(format!("{} B", self.value.read(cx).text().len())).text_size(px(11.)))
            .child(spacer());
        if self.kind == "string" {
            bar = bar.child(
                segments().children([(tr("原文"), false), ("JSON", true)].map(|(title, json)| {
                    segment(title, title, self.json_mode == json, cx, move |d, _, c| {
                        if let Some(form) = &mut d.page.new_key {
                            form.highlight(json, c);
                        }
                    })
                    .h(px(22.))
                    .px_2()
                })),
            );
        }
        if self.kind == "json" && self.value.read(cx).text().len() == 0 {
            let example = "{\n  \"id\": 1046,\n  \"status\": \"new\"\n}";
            bar = bar.child(
                clickable("sample-value", cx, move |d, w, c| {
                    if let Some(form) = &d.page.new_key
                        && form.value.read(c).text().len() == 0
                    {
                        form.value.update(c, |e, c| {
                            e.replace_all(example, w, c);
                            e.focus(w, c);
                        });
                    }
                })
                .px_2()
                .h(px(24.))
                .rounded_md()
                .hover(|r| r.bg(palette::rgb(HOVER)))
                .child(muted(tr("填入示例")).text_color(palette::rgb(BLUE))),
            );
        }
        bar = bar.child(tool(
            "format-new",
            "braces",
            tr("格式化 JSON"),
            MUTED,
            cx,
            |d, w, c| {
                let Some(form) = &mut d.page.new_key else {
                    return;
                };
                let text = form.value.read(c).value().to_string();
                match json::Presentation::new(text) {
                    Ok(json) => {
                        form.highlight(true, c);
                        form.value
                            .update(c, |e, c| e.replace_all(json.pretty, w, c));
                        d.note(tr("草稿已格式化"));
                    }
                    Err(e) => d.fail(tf!("无法格式化 · {e}", "Cannot format · {e}")),
                }
            },
        ));
        bar = bar.child(tool(
            "copy-new",
            "copy",
            tr("复制当前内容"),
            MUTED,
            cx,
            |d, _, c| {
                if let Some(form) = &d.page.new_key {
                    c.write_to_clipboard(ClipboardItem::new_string(
                        form.value.read(c).value().to_string(),
                    ));
                    d.note(tr("已复制当前内容"));
                }
            },
        ));
        col()
            .flex_1()
            .min_h(px(116.))
            .rounded(px(9.))
            .border_1()
            .border_color(palette::rgb(LINE))
            .bg(palette::rgb(CODE))
            .overflow_hidden()
            .child(bar)
            .child(
                div().flex_1().min_h_0().py_2().child(
                    Editor::new(&self.value)
                        .appearance(false)
                        .bordered(false)
                        .readonly(readonly)
                        .h_full()
                        .text_size(px(13.))
                        .line_height(px(23.)),
                ),
            )
    }

    pub fn view(&self, desk: &Desk, cx: &mut Cx) -> Div {
        let pending = desk.pending.is_some();
        let readonly = pending || desk.confirm.is_some();
        let name = self.name.read(cx).value();
        let named = !name.is_empty();
        let header = row()
            .h(px(62.))
            .flex_shrink_0()
            .gap(px(10.))
            .px_5()
            .border_b_1()
            .border_color(palette::rgb(EDGE))
            .child(
                row()
                    .size(px(32.))
                    .rounded(px(8.))
                    .justify_center()
                    .bg(palette::rgb(SELECT))
                    .child(glyph("database-plus", 17., BLUE)),
            )
            .child(
                heading(if self.rebuilding {
                    tr("从草稿重建 Key")
                } else {
                    tr("新建 Key")
                })
                .text_size(px(17.))
                .flex_shrink_0(),
            )
            .child(spacer())
            .child(
                row()
                    .max_w(relative(0.48))
                    .gap(px(7.))
                    .child(glyph("folder", 14., MUTED))
                    .child(
                        muted(if self.original_bytes.is_some() {
                            tr("按原始字节重建").to_string()
                        } else {
                            directory_hint(&name)
                        })
                        .truncate(),
                    ),
            );
        let fields = col()
            .id("new-key-fields")
            .when(pending, |r| {
                r.capture_any_mouse_down(|_, _, c| c.stop_propagation())
            })
            .flex_1()
            .overflow_y_scroll()
            .px_5()
            .py_4()
            .gap(px(15.))
            .child(group(
                if self.original_bytes.is_some() {
                    tr("原始 Key 名称（只读）")
                } else {
                    tr("Key 名称")
                },
                Input::new(&self.name)
                    .prefix(glyph("key-round", 15., MUTED))
                    .font_family(MONO)
                    .readonly(readonly || self.original_bytes.is_some())
                    .min_h(px(36.))
                    .text_size(px(13.))
                    .cleanable(self.original_bytes.is_none()),
            ))
            .child(self.types(desk.widths.compact(cx), cx))
            .child(self.expiration(readonly, cx))
            .child(self.initial_value(readonly, cx));

        let problem = self.problem(cx);
        let ready = named && !pending && !desk.locked && desk.active.is_some() && problem.is_none();
        let (icon, tint, hint) = if desk.locked {
            ("lock", AMBER, tr("解锁后可创建").into())
        } else if !named && self.dirty(cx) {
            ("circle-alert", AMBER, tr("请填写 Key 名称").into())
        } else if let Some(issue) = problem.filter(|_| named) {
            ("circle-alert", AMBER, issue)
        } else if self.rebuilding {
            ("circle-alert", AMBER, tr("仅重建当前草稿中的内容").into())
        } else {
            ("shield-check", MUTED, tr("不会覆盖已有 Key").into())
        };
        let button = if ready {
            btn("create-key", "", true, cx, |d, _, c| {
                d.submit(Edit::Create, c)
            })
            .child(glyph("plus", 14., 0xffffff))
            .child(tr("创建 Key"))
            .h(px(33.))
            .into_any_element()
        } else {
            row()
                .gap(px(6.))
                .h(px(33.))
                .px(px(13.))
                .rounded(px(6.))
                .bg(palette::rgb(SELECT))
                .flex_shrink_0()
                .child(glyph("plus", 14., MUTED))
                .child(muted(if pending {
                    tr("创建中…")
                } else {
                    tr("创建 Key")
                }))
                .into_any_element()
        };
        let footer = row()
            .border_t_1()
            .border_color(palette::rgb(EDGE))
            .px_5()
            .gap_2()
            .h(px(62.))
            .flex_shrink_0()
            .child(glyph(icon, 14., tint))
            .child(
                muted(hint)
                    .text_color(palette::rgb(tint))
                    .truncate()
                    .flex_1(),
            )
            .child(
                btn("cancel-create", tr("取消"), false, cx, |d, w, c| {
                    d.intent(Intent::CancelCreate, w, c)
                })
                .h(px(33.)),
            )
            .child(button);
        col().size_full().child(header).child(fields).child(footer)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn recovered_names_keep_exact_bytes_even_if_the_preview_is_shortened() {
        for key in [b"".as_slice(), b"a\x00b", b"a\xff", b"x\ny", &[0xff; 200]] {
            let (shown, original) = super::recovery_name(key);
            assert!(!shown.is_empty() && !shown.contains('\u{fffd}'));
            assert_eq!(original.as_deref(), Some(key));
        }
        let long = "订单".repeat(500);
        assert_eq!(super::recovery_name(long.as_bytes()), (long, None));
    }

    use super::{PRESETS, check_json, directory_hint, parse_ttl};

    #[test]
    fn shows_only_the_parent_directory_of_a_key() {
        assert_eq!(directory_hint("currency"), "根目录");
        assert_eq!(directory_hint("order:pending:1046"), "order / pending");
        assert_eq!(directory_hint("订单::"), "订单 / (空段)");
    }

    #[test]
    fn ttl_presets_and_custom_seconds_match_the_writer_limits() {
        let actual = PRESETS.map(|(_, seconds)| parse_ttl(seconds).unwrap());
        assert_eq!(actual, [None, Some(3600), Some(86400), Some(604800)]);
        assert_eq!(parse_ttl("1").unwrap(), Some(1));
        assert_eq!(parse_ttl("2147483647").unwrap(), Some(2147483647));
        for invalid in ["0", "-1", "1.5", "1h", "2147483648"] {
            assert!(parse_ttl(invalid).is_err());
        }
    }

    #[test]
    fn json_must_be_complete() {
        assert!(check_json(r#"{"name":"测试"}"#).is_ok());
        assert!(check_json("{").is_err());
    }
}
