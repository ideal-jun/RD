//! Each data type keeps its own row entities so changing type or deleting a
//! middle row never reassigns a focused editor to a different value.
use super::*;
use crate::views::*;
use desk_core::i18n::tr;
use desk_core::tf;
use desk_redis_client::{DraftRow, validate_rows};
use gpui_kit::component::{
    input::{Textarea, TextareaState},
    tooltip::Tooltip,
};
use std::cell::OnceCell;
use std::collections::HashSet;

const EXAMPLE: &str = r#"[["event","created"],["id","1046"]]"#;

fn paste_hint(kind: &str) -> &'static str {
    match kind {
        "hash" => tr("每行两列，用 Tab 分隔字段名和字段值"),
        "zset" => tr("每行两列，用 Tab 分隔成员和分数"),
        "list" => tr("每行一个元素，保留空行"),
        "set" => tr("每行一个成员"),
        _ => tr("每行一条消息，使用 JSON 字段值对数组"),
    }
}

fn parse_paste(kind: &str, text: &str) -> Result<Vec<DraftRow>> {
    if kind == "hash" {
        return crate::grid::parse_table(text);
    }
    ensure!(!text.is_empty(), tr("剪贴板没有文本"));
    let mut rows = Vec::new();
    // Each row mounts one or two native editors. Bound a single paste so an
    // accidental full-column copy cannot create thousands of editors at once.
    for (i, line) in text.lines().enumerate() {
        ensure!(i < 500, tr("一次最多粘贴 500 行，请分批粘贴"));
        ensure!(
            !line.contains(['\r', '\0']),
            tf!(
                "第 {} 行含不支持的控制字符",
                "Row {} contains unsupported control characters",
                i + 1
            )
        );
        let (field, text) = match kind {
            "zset" => line
                .split_once('\t')
                .filter(|(_, right)| !right.contains('\t'))
                .with_context(|| {
                    tf!(
                        "第 {} 行格式不符，{}",
                        "Invalid row {}. {}",
                        i + 1,
                        paste_hint(kind)
                    )
                })?,
            "set" => (line, ""),
            "stream" | "list" => ("", line),
            _ => anyhow::bail!(tr("该类型不支持按行粘贴")),
        };
        rows.push(DraftRow {
            field: field.to_owned(),
            text: text.to_owned(),
        });
    }
    validate_rows(kind, &rows)?;
    Ok(rows)
}

type Multi = Entity<TextareaState>;

enum Entry {
    Hash(Field, Multi),
    List(Multi),
    Set(Field),
    ZSet(Field, Field),
    Stream(Multi),
}

fn track<T: EventEmitter<InputEvent> + 'static>(
    kind: &'static str,
    field: Entity<T>,
    cx: &mut Cx,
) -> Entity<T> {
    cx.subscribe(&field, move |d, field, e: &InputEvent, cx| {
        if matches!(e, InputEvent::Change)
            && let Some(table) = d.rows_mut(kind)
        {
            let corrected = table.occupied.remove(&field.entity_id());
            table.problem.take();
            if corrected && table.occupied.is_empty() {
                d.note(tr("已修改冲突行，提交时将再次检查"));
            }
            cx.notify();
        }
    })
    .detach();
    field
}

impl Entry {
    fn new(kind: &'static str, field: &str, text: &str, w: &mut Window, cx: &mut Cx) -> Self {
        let single = |s: &str, hint: &str, w: &mut Window, cx: &mut Cx| {
            track(kind, input(s, hint, false, w, cx), cx)
        };
        let multi = |hint: &'static str, w: &mut Window, cx: &mut Cx| {
            let area = cx.new(|cx| {
                crate::language::watch_hint!(cx, w, TextareaState);
                TextareaState::new(w, cx)
                    .auto_grow(1, 5)
                    .soft_wrap(true)
                    .placeholder(hint)
                    .default_value(text.to_owned())
            });
            track(kind, area, cx)
        };
        match kind {
            "hash" => Self::Hash(
                single(field, tr("字段名"), w, cx),
                multi(tr("字段值，可留空"), w, cx),
            ),
            "list" => Self::List(multi(tr("输入元素，留空将写入空字符串"), w, cx)),
            "set" => Self::Set(single(field, tr("输入成员"), w, cx)),
            "zset" => Self::ZSet(
                single(field, tr("输入成员"), w, cx),
                single(text, tr("例如 95.5"), w, cx),
            ),
            "stream" => Self::Stream(multi(tr("[[\"字段\",\"值\"]]"), w, cx)),
            _ => unreachable!("scalar editor"),
        }
    }

    fn id(&self) -> EntityId {
        match self {
            Self::Hash(f, _) | Self::Set(f) | Self::ZSet(f, _) => f.entity_id(),
            Self::List(v) | Self::Stream(v) => v.entity_id(),
        }
    }

    fn focus(&self, w: &mut Window, cx: &mut Cx) {
        match self {
            Self::Hash(f, _) | Self::Set(f) | Self::ZSet(f, _) => {
                f.update(cx, |f, c| f.focus(w, c))
            }
            Self::List(v) | Self::Stream(v) => v.update(cx, |f, c| f.focus(w, c)),
        }
        // GPUI installs the native text input handler during paint. Finish the
        // focus change before the next keystroke can reach the previous cell.
        w.defer(cx, |window, cx| window.draw(cx).clear(cx));
    }

    fn dirty(&self, cx: &App) -> bool {
        let filled = |f: &Field| f.read(cx).text().len() != 0;
        match self {
            Self::Hash(f, v) => filled(f) || v.read(cx).text().len() != 0,
            Self::List(v) | Self::Stream(v) => v.read(cx).text().len() != 0,
            Self::Set(f) => filled(f),
            Self::ZSet(f, s) => filled(f) || filled(s),
        }
    }

    // Arbitrary Hash values and List elements need no checks. Only materialize
    // them at submission so that typing never copies every large value.
    fn validation_row(&self, cx: &App) -> DraftRow {
        let read = |f: &Field| f.read(cx).text().to_string();
        let (field, text) = match self {
            Self::Hash(f, _) | Self::Set(f) => (read(f), String::new()),
            Self::List(_) => (String::new(), String::new()),
            Self::Stream(v) => (String::new(), v.read(cx).text().to_string()),
            Self::ZSet(f, s) => (read(f), read(s)),
        };
        DraftRow { field, text }
    }

    fn cells(&self, n: usize, readonly: bool) -> Div {
        let field = |f: &Field, label: &str| {
            Input::new(f)
                .aria_label(tf!("第 {n} 行{label}", "Row {n} · {label}"))
                .readonly(readonly)
                .min_h(px(38.))
                .text_size(px(13.))
        };
        let value = |v: &Multi, label: &str| {
            Textarea::new(v)
                .aria_label(tf!("第 {n} 行{label}", "Row {n} · {label}"))
                .readonly(readonly)
                .min_h(px(34.))
                .text_size(px(13.))
                .line_height(px(20.))
        };
        let cells = row().flex_1().gap_2().items_start();
        match self {
            Self::Hash(f, v) => cells
                .child(div().w(relative(0.36)).child(field(f, tr("字段名"))))
                .child(div().min_w_0().flex_1().child(value(v, tr("字段值")))),
            Self::ZSet(f, s) => cells
                .child(div().min_w_0().flex_1().child(field(f, tr("成员"))))
                .child(div().w(relative(0.36)).child(field(s, tr("分数")))),
            Self::Set(f) => cells.child(field(f, tr("成员"))),
            Self::List(v) => cells.child(value(v, tr("元素"))),
            Self::Stream(v) => cells.child(value(v, tr("消息")).font_family(MONO)),
        }
    }

    fn actions(&self, n: usize, cx: &mut Cx) -> Div {
        let actions = row().mt(px(5.)).flex_shrink_0();
        let (Self::Hash(_, v) | Self::List(v) | Self::Stream(v)) = self else {
            return actions;
        };
        let source = v.clone();
        let target = v.clone();
        actions.child(
            row()
                .invisible()
                .group_hover("draft-row", |r| r.visible())
                .child(tool(
                    "format-row",
                    "braces",
                    tr("格式化该行 JSON"),
                    MUTED,
                    cx,
                    move |d, w, c| match json::Presentation::new(target.read(c).text().to_string())
                    {
                        Ok(json) => {
                            target.update(c, |e, c| {
                                e.replace_all(json.pretty, w, c);
                                e.focus(w, c);
                            });
                            d.note(tf!("已格式化第 {n} 行", "Formatted row {n}"));
                        }
                        Err(e) => d.fail(tf!(
                            "第 {n} 行无法格式化 · {e}",
                            "Cannot format row {n} · {e}"
                        )),
                    },
                ))
                .child(tool(
                    "copy-row",
                    "copy",
                    tr("复制该行内容"),
                    MUTED,
                    cx,
                    move |d, _, c| {
                        c.write_to_clipboard(ClipboardItem::new_string(
                            source.read(c).text().to_string(),
                        ));
                        d.note(tf!("已复制第 {n} 行内容", "Copied row {n}"));
                    },
                )),
        )
    }
}

pub(super) struct Append {
    pub table: Rows,
    pub position: InsertAt,
}

impl Desk {
    fn rows_mut(&mut self, kind: &str) -> Option<&mut Rows> {
        if let Some(form) = &mut self.live.database.page.new_key {
            return form.tables.get_mut(kind);
        }
        self.live
            .database
            .page
            .appending
            .as_mut()
            .map(|a| &mut a.table)
            .filter(|table| table.kind == kind)
    }
}

pub(super) struct Rows {
    kind: &'static str,
    entries: Vec<Entry>,
    occupied: HashSet<EntityId>,
    removed: Option<(usize, Entry, bool)>,
    scroll: ScrollHandle,
    // Keep unrelated repaints (e.g. monitoring ticks) from reparsing every message.
    problem: OnceCell<Option<String>>,
}

impl Rows {
    pub(super) fn new(
        kind: &'static str,
        field: &str,
        text: &str,
        w: &mut Window,
        cx: &mut Cx,
    ) -> Self {
        Self::with_entries(kind, vec![Entry::new(kind, field, text, w, cx)])
    }

    pub(super) fn from_draft(
        kind: &'static str,
        data: &[DraftRow],
        w: &mut Window,
        cx: &mut Cx,
    ) -> Self {
        Self::with_entries(
            kind,
            data.iter()
                .map(|r| Entry::new(kind, &r.field, &r.text, w, cx))
                .collect(),
        )
    }

    fn with_entries(kind: &'static str, entries: Vec<Entry>) -> Self {
        Self {
            kind,
            entries,
            occupied: HashSet::new(),
            removed: None,
            scroll: ScrollHandle::new(),
            problem: OnceCell::new(),
        }
    }

    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(super) fn focus(&self, i: usize, w: &mut Window, cx: &mut Cx) {
        if let Some(entry) = self.entries.get(i) {
            self.scroll.scroll_to_item(i);
            entry.focus(w, cx);
        }
    }

    pub(super) fn mark_occupied(&mut self, indices: &[usize], w: &mut Window, cx: &mut Cx) {
        self.occupied = indices
            .iter()
            .filter_map(|&i| self.entries.get(i).map(Entry::id))
            .collect();
        self.problem.take();
        if let Some(&first) = indices.first() {
            self.focus(first, w, cx);
        }
    }

    pub(super) fn dirty(&self, cx: &App) -> bool {
        self.entries.len() != 1 || self.entries[0].dirty(cx)
    }

    pub(super) fn problem(&self, cx: &App) -> Option<String> {
        self.problem
            .get_or_init(|| self.validate(cx).err().map(|e| e.to_string()))
            .clone()
    }

    fn validate(&self, cx: &App) -> Result<Vec<DraftRow>> {
        if !self.occupied.is_empty()
            && let Some(i) = self
                .entries
                .iter()
                .position(|entry| self.occupied.contains(&entry.id()))
        {
            let what = if self.kind == "hash" {
                tr("字段")
            } else {
                tr("成员")
            };
            anyhow::bail!(tf!(
                "第 {} 行{what}已存在，请修改或移除",
                "Row {} · {what} already exists. Edit or remove.",
                i + 1
            ));
        }
        let rows: Vec<_> = self
            .entries
            .iter()
            .map(|entry| entry.validation_row(cx))
            .collect();
        validate_rows(self.kind, &rows)?;
        Ok(rows)
    }

    pub(super) fn checked(&self, cx: &App) -> Result<Vec<DraftRow>> {
        let mut rows = self.validate(cx)?;
        for (entry, row) in self.entries.iter().zip(&mut rows) {
            if let Entry::Hash(_, v) | Entry::List(v) = entry {
                row.text = v.read(cx).text().to_string();
            }
        }
        Ok(rows)
    }

    fn add(&mut self, w: &mut Window, cx: &mut Cx) {
        let entry = Entry::new(self.kind, "", "", w, cx);
        entry.focus(w, cx);
        self.entries.push(entry);
        self.problem.take();
        self.scroll.scroll_to_bottom();
    }

    fn remove(&mut self, id: EntityId, w: &mut Window, cx: &mut Cx) {
        if let Some(i) = self.entries.iter().position(|entry| entry.id() == id) {
            self.removed = Some((i, self.entries.remove(i), self.occupied.remove(&id)));
            self.problem.take();
            if let Some(next) = self.entries.get(i).or_else(|| self.entries.last()) {
                next.focus(w, cx);
            }
        }
    }

    fn undo_remove(&mut self, w: &mut Window, cx: &mut Cx) {
        if let Some((index, entry, occupied)) = self.removed.take() {
            if occupied {
                self.occupied.insert(entry.id());
            }
            let i = index.min(self.entries.len());
            self.entries.insert(i, entry);
            self.problem.take();
            self.focus(i, w, cx);
        }
    }

    fn paste(&mut self, w: &mut Window, cx: &mut Cx) -> Result<usize> {
        let text = cx
            .read_from_clipboard()
            .and_then(|clip| clip.text())
            .context(tr("剪贴板没有文本"))?;
        let rows = parse_paste(self.kind, &text)?;
        // Only replace the pristine placeholder, never another row in a populated draft.
        if !self.dirty(cx) {
            self.entries.clear();
        }
        let first = self.entries.len();
        self.entries.extend(
            rows.iter()
                .map(|r| Entry::new(self.kind, &r.field, &r.text, w, cx)),
        );
        self.problem.take();
        self.focus(first, w, cx);
        Ok(rows.len())
    }

    fn header(&self, cx: &mut Cx) -> Div {
        let (title, hint) = match self.kind {
            "hash" => (tr("字段"), tr("字段名不可重复")),
            "list" => (tr("元素"), tr("按行序写入")),
            "set" | "zset" => (tr("成员"), tr("成员不可重复")),
            _ => (tr("消息"), tr("每行一条，自动生成 ID")),
        };
        let kind = self.kind;
        let mut bar = row()
            .h(px(44.))
            .px_3()
            .gap_2()
            .flex_shrink_0()
            .bg(palette::rgb(PANEL))
            .border_b_1()
            .border_color(palette::rgb(EDGE))
            .child(label(title).flex_shrink_0())
            .child(badge(self.entries.len().to_string(), type_style(kind).1))
            .child(muted(hint).text_size(px(11.)).truncate().flex_1());
        if self.removed.is_some() {
            bar = bar.child(tool(
                "undo-remove",
                "undo-2",
                tr("撤销上次删行"),
                BLUE,
                cx,
                move |d, w, c| {
                    if let Some(table) = d.rows_mut(kind) {
                        table.undo_remove(w, c);
                        d.note(tr("已恢复上次移除的草稿行"));
                    }
                },
            ));
        }
        if kind == "stream"
            && let Some(Entry::Stream(empty)) = self
                .entries
                .iter()
                .find(|entry| matches!(entry, Entry::Stream(v) if v.read(cx).text().len() == 0))
        {
            let empty = empty.clone();
            bar = bar.child(
                clickable("message-sample", cx, move |d, w, c| {
                    if let Some(table) = d.rows_mut(kind) {
                        table.problem.take();
                    }
                    empty.update(c, |v, c| {
                        if v.text().len() == 0 {
                            v.replace_all(EXAMPLE, w, c);
                            v.focus(w, c);
                        }
                    });
                })
                .px_1()
                .child(muted(tr("填入示例")).text_color(palette::rgb(BLUE))),
            );
        }
        let paste = clickable("paste-rows", cx, move |d, w, c| {
            if let Some(table) = d.rows_mut(kind) {
                match table.paste(w, c) {
                    Ok(n) => d.note(tf!(
                        "已粘贴 {n} 行到草稿，请核对后提交",
                        "Pasted {n} rows. Review before submitting."
                    )),
                    Err(error) => d.fail(tf!("未粘贴 · {error}", "Paste failed · {error}")),
                }
            }
        })
        .gap_1()
        .rounded_md()
        .hover(|r| r.bg(palette::rgb(HOVER)))
        .h(px(27.))
        .px_1()
        .child(glyph("clipboard-paste", 14., MUTED))
        .child(muted(tr("粘贴多行")))
        .tooltip(move |w, c| Tooltip::new(paste_hint(kind)).build(w, c));
        bar.child(paste).child(
            btn("add-row", "", false, cx, move |d, w, c| {
                if let Some(table) = d.rows_mut(kind) {
                    table.add(w, c);
                }
            })
            .px_2()
            .h(px(27.))
            .child(glyph("plus", 14., BLUE))
            .child(tr("新增行")),
        )
    }

    pub(super) fn view(&self, readonly: bool, cx: &mut Cx) -> Div {
        let kind = self.kind;
        let columns = row()
            .flex_1()
            .gap_2()
            .when(kind == "hash", |r| {
                r.child(muted(tr("字段名")).w(relative(0.36)))
                    .child(muted(tr("字段值")).flex_1())
            })
            .when(kind == "zset", |r| {
                r.child(muted(tr("成员")).flex_1())
                    .child(muted(tr("分数")).w(relative(0.36)))
            })
            .when(kind == "list", |r| r.child(muted(tr("元素值"))))
            .when(kind == "set", |r| r.child(muted(tr("成员值"))))
            .when(kind == "stream", |r| {
                r.child(muted(tr("消息内容 · JSON 字段值对")))
            });
        let mut list = col()
            .id("draft-rows")
            .flex_1()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .px_3()
            .pt_1()
            .pb_2()
            .gap_2();
        for (i, entry) in self.entries.iter().enumerate() {
            let n = i + 1;
            let id = entry.id();
            let remove = clickable("remove-row", cx, move |d, w, c| {
                if let Some(table) = d.rows_mut(kind) {
                    table.remove(id, w, c);
                    d.note(tf!(
                        "已移除草稿第 {n} 行，可撤销",
                        "Removed row {n}. Undo available."
                    ));
                }
            })
            .size(px(28.))
            .justify_center()
            .rounded_md()
            .hover(|r| r.bg(palette::rgb(0x46272e)))
            .child(glyph("trash", 14., MUTED))
            .tooltip(move |w, c| Tooltip::new(tf!("删除第 {n} 行", "Remove row {n}")).build(w, c));
            list = list.child(
                row()
                    .id(("draft-row", id))
                    .group("draft-row")
                    .items_start()
                    .gap_2()
                    .flex_shrink_0()
                    .child(
                        mono(n.to_string())
                            .w(px(26.))
                            .mt(px(10.))
                            .text_size(px(12.))
                            .text_color(palette::rgb(if self.occupied.contains(&id) {
                                AMBER
                            } else {
                                MUTED
                            })),
                    )
                    .child(entry.cells(n, readonly))
                    .child(entry.actions(n, cx).child(remove)),
            );
        }
        if self.entries.is_empty() {
            list = list.child(
                row()
                    .justify_center()
                    .py_4()
                    .child(muted(tr("点击「新增行」添加第一项"))),
            );
        }
        col()
            .flex_1()
            .min_h(px(144.))
            .rounded(px(9.))
            .border_1()
            .border_color(palette::rgb(LINE))
            .bg(palette::rgb(CODE))
            .overflow_hidden()
            .child(self.header(cx))
            .child(
                row()
                    .h(px(32.))
                    .px_3()
                    .gap_2()
                    .flex_shrink_0()
                    .child(muted("#").w(px(26.)))
                    .child(columns)
                    .child(div().w(px(if matches!(kind, "hash" | "list" | "stream") {
                        84.
                    } else {
                        28.
                    }))),
            )
            .child(list)
    }
}

#[cfg(test)]
mod tests {
    use super::parse_paste;

    #[test]
    fn paste_preserves_values_order_and_empty_list_elements() {
        let rows = parse_paste("list", "  a  \r\n\r\n  a  \r\n").unwrap();
        assert_eq!(
            rows.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
            ["  a  ", "", "  a  "]
        );
        let rows = parse_paste("hash", "用户\t小王\r\n空值\t\r\n").unwrap();
        assert_eq!((&*rows[0].field, &*rows[0].text), ("用户", "小王"));
        assert_eq!(rows[1].text, "");
        assert_eq!(
            parse_paste("zset", "A\t1\nB\t-1.5").unwrap()[1].text,
            "-1.5"
        );
        assert_eq!(
            parse_paste("set", " blue \nred").unwrap()[0].field,
            " blue "
        );
        assert_eq!(
            parse_paste("stream", "[[\"k\",\"1\"]]\n[[\"k\",\"2\"]]")
                .unwrap()
                .len(),
            2
        );
    }

    #[test]
    fn invalid_paste_is_rejected_as_a_whole() {
        for (kind, text) in [
            ("hash", "a\tfirst\nb"),
            ("hash", "a\tfirst\textra"),
            ("zset", "one\t1\ntwo\tNaN"),
            ("set", "same\nsame"),
            ("stream", "[[\"k\",\"1\"]]\n[]"),
            ("list", ""),
        ] {
            assert!(parse_paste(kind, text).is_err());
        }
        assert!(parse_paste("list", &"x\n".repeat(501)).is_err());
    }
}
