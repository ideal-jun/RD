//! A Hash grid belongs to a single tab. Only edited cells participate in WATCH.
use super::*;
use crate::views::*;
use desk_core::i18n::tr;
use desk_core::tf;
use desk_redis_client::{DraftRow, HashEdit, Row, validate_rows};
use gpui_kit::component::{
    input::{Escape, Paste, Textarea, TextareaState},
    tooltip::Tooltip,
};

fn quote(value: &str) -> String {
    if value.contains(['\t', '\n', '"']) {
        format!("\"{}\"", value.replace('"', "\"\""))
    } else {
        value.to_owned()
    }
}

// Excel and Numbers put quoted cells with embedded tabs and newlines on the clipboard.
pub fn parse_table(input: &str) -> Result<Vec<DraftRow>> {
    ensure!(!input.is_empty(), tr("剪贴板没有文本"));
    ensure!(
        input.len() <= 8 * 1024 * 1024,
        tr("剪贴板超过 8 MiB，请分批粘贴")
    );
    let normalized = input.replace("\r\n", "\n");
    let mut chars = normalized.chars().peekable();
    let mut rows = vec![];
    while chars.peek().is_some() {
        let n = rows.len() + 1;
        ensure!(n <= 500, tr("一次最多粘贴 500 行"));
        let mut cell = || -> Result<(String, Option<char>)> {
            let mut out = String::new();
            if chars.next_if_eq(&'"').is_some() {
                loop {
                    let ch = chars.next().with_context(|| {
                        tf!("第 {n} 行引号未闭合", "Row {n} has unclosed quotes")
                    })?;
                    if ch == '"' && chars.next_if_eq(&'"').is_none() {
                        break;
                    }
                    out.push(ch);
                }
            } else {
                while let Some(ch) = chars.next_if(|c| !matches!(c, '\t' | '\n')) {
                    out.push(ch);
                }
            }
            ensure!(
                !out.contains(['\0', '\r']),
                tf!(
                    "第 {n} 行含不支持的控制字符",
                    "Row {n} contains unsupported control characters"
                )
            );
            Ok((out, chars.next()))
        };
        let (field, end) = cell()?;
        ensure!(
            end == Some('\t'),
            tf!(
                "第 {n} 行请用 Tab 分隔字段和值",
                "Separate field and value with a tab on row {n}"
            )
        );
        let (text, end) = cell()?;
        ensure!(
            end.is_none() || end == Some('\n'),
            tf!(
                "第 {n} 行仅支持字段、值两列",
                "Expected two columns on row {n}"
            )
        );
        ensure!(
            text.len() <= 512 * 1024,
            tf!("第 {n} 行的值超过 512 KiB", "Row {n} exceeds 512 KiB")
        );
        rows.push(DraftRow { field, text });
    }
    validate_rows("hash", &rows)?;
    Ok(rows)
}

struct Cell {
    field: String,
    base: Option<String>,
    editor: Entity<TextareaState>,
    checked: bool,
}
impl Cell {
    fn new(field: String, base: Option<String>, text: &str, w: &mut Window, cx: &mut Cx) -> Self {
        let editor = cx.new(|c| {
            crate::language::watch_hint!(c, w, TextareaState);
            TextareaState::new(w, c)
                .rows(2)
                .soft_wrap(true)
                .placeholder(tr("空字符串"))
                .default_value(text.to_owned())
        });
        cx.subscribe(&editor, |_, _, event: &InputEvent, c| {
            if matches!(event, InputEvent::Change) {
                c.notify();
            }
        })
        .detach();
        Self {
            field,
            base,
            editor,
            checked: false,
        }
    }
    fn text(&self, cx: &App) -> String {
        self.editor.read(cx).text().to_string()
    }
    fn changed(&self, cx: &App) -> bool {
        self.base
            .as_ref()
            .is_none_or(|s| self.editor.read(cx).text() != s.as_str())
    }
}

pub struct Grid {
    cells: Vec<Cell>,
    scroll: UniformListScrollHandle,
    message: Option<String>,
    skipped: usize,
    conflicts: HashMap<String, Option<String>>,
    pub refresh_on_exit: bool,
}
impl Grid {
    pub fn dirty(&self, cx: &App) -> bool {
        self.cells.iter().any(|r| r.changed(cx))
    }
    fn changes(&self, cx: &App) -> Vec<HashEdit> {
        self.cells
            .iter()
            .filter(|r| r.changed(cx))
            .map(|r| HashEdit {
                field: r.field.clone(),
                original: r.base.clone(),
                value: r.text(cx),
            })
            .collect()
    }
    pub fn mark_conflicts(&mut self, conflicts: HashMap<String, Option<String>>) {
        self.conflicts = conflicts;
        self.refresh_on_exit = true;
        if let Some(i) = self
            .cells
            .iter()
            .position(|r| self.conflicts.contains_key(&r.field))
        {
            self.scroll.scroll_to_item(i, ScrollStrategy::Center);
        }
        self.message = Some(tf!(
            "{} 行冲突，整批未写入。请复制草稿后重新读取，或撤回冲突行。",
            "{} conflicts. Nothing written. Copy drafts before reloading or discard conflicting rows.",
            self.conflicts.len()
        ));
    }

    fn paste(&mut self, raw: &str, w: &mut Window, cx: &mut Cx) -> Result<usize> {
        let rows = parse_table(raw)?;
        let mut map: HashMap<_, _> = self
            .cells
            .iter()
            .enumerate()
            .map(|(i, r)| (r.field.clone(), i))
            .collect();
        let mut size = self.cells.len();
        for (i, r) in rows.iter().enumerate() {
            if let Some(&idx) = map.get(&r.field) {
                ensure!(
                    !self.cells[idx].changed(cx) || self.cells[idx].text(cx) == r.text,
                    tf!(
                        "第 {} 行字段已有草稿，请先保存或撤回该行",
                        "Row {} has a draft. Save or revert it first.",
                        i + 1
                    )
                );
            } else {
                size += 1;
            }
        }
        ensure!(size <= 1000, tr("表格最多 1000 行，请分批提交"));
        let start = map.get(&rows[0].field).copied().unwrap_or(self.cells.len());
        for r in &mut self.cells {
            r.checked = false;
        }
        let count = rows.len();
        for r in rows {
            if let Some(i) = map.remove(&r.field) {
                let cell = &mut self.cells[i];
                cell.editor.update(cx, |ed, c| ed.set_value(r.text, w, c));
                cell.checked = true;
            } else {
                let mut cell = Cell::new(r.field, None, &r.text, w, cx);
                cell.checked = true;
                self.cells.push(cell);
            }
        }
        self.scroll.scroll_to_item(start, ScrollStrategy::Center);
        Ok(count)
    }
}
impl Desk {
    pub fn open_grid(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.pending.is_some() || self.page.dirty(cx) {
            self.fail(tr("请先保存或撤回当前编辑"));
            return;
        }
        self.cancel_observation();
        let Some(d) = self.page.doc.as_ref().filter(|d| d.kind == "hash") else {
            return;
        };
        if d.rows.len() > 1000
            || d.rows
                .iter()
                .map(|r| r.field.len() + r.text.len())
                .sum::<usize>()
                > 8 * 1024 * 1024
        {
            self.fail(tr("当前页超过 1000 行或 8 MiB，请先缩小筛选范围"));
            return;
        }
        let mut seen = std::collections::HashSet::new();
        let mut cells = vec![];
        let mut selected = 0;
        for (i, r) in d.rows.iter().enumerate() {
            if r.binary || r.field.is_empty() || r.field.contains('\r') || !seen.insert(&r.field) {
                continue;
            }
            if i == self.page.selected {
                selected = cells.len();
            }
            cells.push(Cell::new(
                r.field.clone(),
                Some(r.text.clone()),
                &r.text,
                w,
                cx,
            ));
        }
        let scroll = UniformListScrollHandle::new();
        if !cells.is_empty() {
            scroll.scroll_to_item(selected, ScrollStrategy::Center);
        }
        self.page.grid = Some(Grid {
            skipped: d.rows.len() - cells.len(),
            conflicts: HashMap::new(),
            refresh_on_exit: false,
            cells,
            scroll,
            message: None,
        });
        self.page.clear_find(cx);
        self.page.inline = None;
        w.focus(&self.focus, cx);
    }
    pub fn copy_grid(&mut self, cx: &mut Cx) {
        let Some(g) = &self.page.grid else { return };
        let text = g
            .cells
            .iter()
            .filter(|r| r.checked)
            .map(|r| format!("{}\t{}", quote(&r.field), quote(&r.text(cx))))
            .collect::<Vec<_>>();
        if text.is_empty() {
            self.fail(tr("请先勾选要复制的行"));
            return;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(text.join("\n")));
        self.note(tf!("已复制 {} 行字段和值", "Copied {} rows", text.len()));
    }
    pub fn paste_grid(&mut self, w: &mut Window, cx: &mut Cx) {
        if self.locked || self.pending.is_some() || self.confirm.is_some() {
            self.fail(tr("请先解锁或等待写入完成"));
            return;
        }
        let Some(g) = &mut self.page.grid else { return };
        let result = cx
            .read_from_clipboard()
            .and_then(|c| c.text())
            .context(tr("剪贴板没有文本"))
            .and_then(|s| g.paste(&s, w, cx));
        match result {
            Ok(n) => {
                g.message = None;
                self.note(tf!(
                    "已粘贴 {n} 行至草稿，核对后再保存",
                    "Pasted {n} rows. Review before saving."
                ));
            }
            Err(e) => {
                g.message = Some(e.to_string());
                self.fail(e.to_string());
            }
        }
    }
    pub fn grid_key(&mut self, key: &str, primary: bool, w: &mut Window, cx: &mut Cx) -> bool {
        let Some(grid) = &self.page.grid else {
            return false;
        };
        if self.pending.is_some() {
            return false;
        }
        let on_table = self.focus.is_focused(w);
        let on_cell = grid
            .cells
            .iter()
            .any(|cell| cell.editor.focus_handle(cx).is_focused(w));
        match key {
            "s" if primary => self.save_grid(cx),
            "escape" if on_cell => w.focus(&self.focus, cx),
            "escape" if on_table => self.intent(Intent::CloseGrid, w, cx),
            "c" if primary && on_table => self.copy_grid(cx),
            "v" if primary
                && (on_table
                    || (on_cell
                        && cx
                            .read_from_clipboard()
                            .and_then(|c| c.text())
                            .is_some_and(|t| t.contains('\t')))) =>
            {
                self.paste_grid(w, cx)
            }
            _ => return false,
        }
        true
    }
    fn revert_grid_row(&mut self, i: usize, w: &mut Window, cx: &mut Cx) {
        if self.pending.is_some() {
            return;
        }
        let page = &mut self.live.database.page;
        let Some(g) = &mut page.grid else { return };
        let Some(cell) = g.cells.get_mut(i) else {
            return;
        };
        let conflict = g.conflicts.remove(&cell.field);
        let had_conflict = conflict.is_some();
        if let Some(latest) = conflict {
            cell.base = latest;
            if let (Some(doc), Some(text)) = (&mut page.doc, &cell.base) {
                for row in doc
                    .rows
                    .iter_mut()
                    .filter(|r| !r.binary && r.field == cell.field)
                {
                    row.text.clone_from(text);
                }
            }
        }
        if let Some(original) = cell.base.clone() {
            cell.editor.update(cx, |f, c| f.set_value(original, w, c));
        } else {
            g.cells.remove(i);
        }
        g.message = None;
        if had_conflict {
            self.note(tr("已撤回冲突行，返回时将重新读取本页"));
        }
    }
    pub fn save_grid(&mut self, cx: &mut Cx) {
        if self.locked || self.active.is_none() {
            self.fail(tr("请先连接并解锁"));
            return;
        }
        let (Some(g), Some(doc)) = (&self.page.grid, &self.page.doc) else {
            return;
        };
        let changes = g.changes(cx);
        if changes.is_empty() {
            self.fail(tr("没有待保存的修改"));
            return;
        }
        self.confirm = Some(Confirm::Save(Change::for_key(
            doc.key.clone(),
            doc.kind.clone(),
            Edit::PatchHash(changes),
        )));
    }
    pub fn grid_saved(&mut self, edits: Vec<HashEdit>, w: &mut Window, cx: &mut Cx) {
        let page = &mut self.live.database.page;
        let (Some(g), Some(d)) = (&mut page.grid, &mut page.doc) else {
            return;
        };
        let count = edits.len();
        let mut map: HashMap<_, _> = edits.into_iter().map(|r| (r.field, r.value)).collect();
        for cell in &mut g.cells {
            if let Some(v) = map.get(&cell.field) {
                cell.base = Some(v.clone());
                g.conflicts.remove(&cell.field);
            }
        }
        for r in &mut d.rows {
            if !r.binary
                && let Some(v) = map.remove(&r.field)
            {
                r.text = v;
            }
        }
        if !map.is_empty() {
            d.total = None;
            if d.mode == MemberMode::Browse
                && d.filter.is_empty()
                && d.cursor == 0
                && d.next.is_none()
            {
                for cell in &g.cells {
                    if let Some(text) = map.remove(&cell.field) {
                        d.rows.push(Row {
                            field: cell.field.clone(),
                            text,
                            ..Default::default()
                        });
                    }
                }
                d.total = Some(d.rows.len() as u64);
            }
        }
        g.message = None;
        // Keep the mounted grid, checkboxes and scroll handle across the write.
        let grid = page.grid.take();
        self.select(self.page.selected, w, cx);
        self.page.grid = grid;
        self.note(tf!(
            "已保存 {count} 项，表格位置已保留",
            "Saved {count} items. Table position retained."
        ));
    }
}

impl Grid {
    pub fn view(&self, desk: &Desk, cx: &mut Cx) -> Div {
        let dirty = self.cells.iter().filter(|r| r.changed(cx)).count();
        let checked = self.cells.iter().filter(|r| r.checked).count();
        let all = checked > 0 && checked == self.cells.len();
        let readonly = desk.locked || desk.pending.is_some() || desk.confirm.is_some();
        let mut header = row()
            .gap_2()
            .flex_shrink_0()
            .child(label(tr("表格编辑")))
            .child(muted(tf!("已选 {checked} 行", "{checked} selected")).truncate())
            .child(spacer())
            .child(
                btn("grid-copy", tr("复制选中"), false, cx, |s, _, c| {
                    s.copy_grid(c)
                })
                .px_2(),
            )
            .child(
                btn("grid-paste", tr("批量粘贴"), false, cx, |s, w, c| {
                    s.paste_grid(w, c)
                })
                .px_2()
                .child(glyph("clipboard-paste", 14., BLUE))
                .when(readonly, |r| r.opacity(0.45)),
            );
        if desk.widths.compact(cx) {
            header = header.gap_1();
        }
        let rows = uniform_list(
            ("grid", desk.page.id),
            self.cells.len(),
            cx.processor(move |s, range: std::ops::Range<usize>, _, c| {
                range
                    .filter_map(|i| {
                        let grid = s.page.grid.as_ref()?;
                        let r = grid.cells.get(i)?;
                        let conflict = grid.conflicts.contains_key(&r.field);
                        let changed = r.changed(c);
                        let (mark, tint) = if conflict {
                            (tr("冲突"), RED)
                        } else if r.base.is_none() {
                            (tr("新增"), GREEN)
                        } else if changed {
                            (tr("修改"), AMBER)
                        } else {
                            ("", MUTED)
                        };
                        let field = r.field.clone();
                        Some(
                            row()
                                .id(("grid-row", i))
                                .gap_2()
                                .w_full()
                                .h(px(55.))
                                .px_2()
                                .border_t_1()
                                .border_color(palette::rgb(EDGE))
                                .when(r.checked, |el| el.bg(palette::rgb(SELECT).opacity(0.65)))
                                .when(conflict, |el| el.bg(palette::rgb(RED).opacity(0.11)))
                                .child(
                                    clickable(format!("grid-mark-{i}"), c, move |s, w, c| {
                                        if let Some(r) =
                                            s.page.grid.as_mut().and_then(|g| g.cells.get_mut(i))
                                        {
                                            r.checked = !r.checked;
                                        }
                                        w.focus(&s.focus, c);
                                    })
                                    .gap_2()
                                    .px_1()
                                    .w(relative(0.32))
                                    .h_full()
                                    .child(glyph(
                                        if r.checked { "square-check" } else { "square" },
                                        15.,
                                        if r.checked { BLUE } else { MUTED },
                                    ))
                                    .child(
                                        mono(preview(&field, 100))
                                            .flex_1()
                                            .truncate()
                                            .text_size(px(12.))
                                            .text_color(palette::rgb(BLUE)),
                                    )
                                    .tooltip(move |w, c| Tooltip::new(field.clone()).build(w, c)),
                                )
                                .child(
                                    div().min_w_0().flex_1().child(
                                        Textarea::new(&r.editor)
                                            .aria_label(tf!(
                                                "第 {} 行字段值",
                                                "Value on row {}",
                                                i + 1
                                            ))
                                            .readonly(readonly)
                                            .text_size(px(12.))
                                            .line_height(px(17.)),
                                    ),
                                )
                                .child(muted(mark).w(px(28.)).text_color(palette::rgb(tint)))
                                .child(div().w(px(28.)).when(changed || conflict, |el| {
                                    el.child(tool(
                                        "revert-cell",
                                        "rotate-ccw",
                                        match grid.conflicts.get(&r.field) {
                                            Some(Some(_)) => tr("撤回并采用服务器值"),
                                            Some(None) => tr("移除冲突行，返回时刷新"),
                                            None => tr("撤回这一行"),
                                        },
                                        MUTED,
                                        c,
                                        move |s, w, c| s.revert_grid_row(i, w, c),
                                    ))
                                })),
                        )
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .w_full()
        .flex_1();
        let hint = self.message.clone().unwrap_or_else(|| {
            if self.skipped > 0 {
                tf!(
                    "已跳过 {} 行二进制、空字段名或重复项",
                    "Skipped {} binary, unnamed or duplicate rows",
                    self.skipped
                )
            } else {
                tr("粘贴两列，用 Tab 分隔字段和值。未加载的字段只尝试新增。").into()
            }
        });
        col()
            .gap_2()
            .flex_1()
            .min_h_0()
            // Input actions run before the window key-down handler. Only
            // intercept TSV here, leaving ordinary text to the focused cell.
            .capture_action(cx.listener(|s, _: &Paste, w, c| {
                if c.read_from_clipboard()
                    .and_then(|v| v.text())
                    .is_some_and(|t| t.contains('\t'))
                {
                    c.stop_propagation();
                    w.prevent_default();
                    s.paste_grid(w, c);
                    c.notify();
                }
            }))
            .capture_action(cx.listener(|s, _: &Escape, w, c| {
                c.stop_propagation();
                w.focus(&s.focus, c);
            }))
            .child(header)
            .child(
                col()
                    .flex_1()
                    .min_h_0()
                    .overflow_hidden()
                    .border_1()
                    .rounded_lg()
                    .border_color(palette::rgb(EDGE))
                    .child(
                        row()
                            .h(px(32.))
                            .px_2()
                            .gap_2()
                            .flex_shrink_0()
                            .bg(palette::rgb(PANEL))
                            .child(
                                clickable("grid-select", cx, move |s, w, c| {
                                    if let Some(g) = &mut s.page.grid {
                                        for r in &mut g.cells {
                                            r.checked = !all;
                                        }
                                    }
                                    w.focus(&s.focus, c);
                                })
                                .gap_2()
                                .px_1()
                                .w(relative(0.32))
                                .child(glyph(
                                    if all { "square-check" } else { "square" },
                                    15.,
                                    BLUE,
                                ))
                                .child(muted(tr("字段"))),
                            )
                            .child(muted(tr("值")))
                            .child(spacer())
                            .child(muted(tr("状态")).w(px(64.))),
                    )
                    .child(rows),
            )
            .child(
                muted(hint.clone())
                    .text_color(palette::rgb(if self.message.is_some() {
                        RED
                    } else {
                        MUTED
                    }))
                    .truncate()
                    .id("grid-hint")
                    .tooltip(move |w, c| Tooltip::new(hint.clone()).build(w, c)),
            )
            .child(
                row()
                    .gap_2()
                    .flex_shrink_0()
                    .child(
                        muted(tf!(
                            "{} 行 · {dirty} 项改动",
                            "{} rows · {dirty} changes",
                            self.cells.len()
                        ))
                        .truncate(),
                    )
                    .child(spacer())
                    .child(btn("grid-leave", tr("返回"), false, cx, |s, w, c| {
                        s.intent(Intent::CloseGrid, w, c)
                    }))
                    .child(
                        btn(
                            "grid-save",
                            tf!("保存 {dirty} 项", "Save {dirty}"),
                            true,
                            cx,
                            |s, _, c| s.save_grid(c),
                        )
                        .when(readonly || dirty == 0, |r| r.opacity(0.45)),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_table, quote};
    #[test]
    fn copied_cells_round_trip() {
        let pairs = [
            ("姓名", "小林"),
            ("备注", "北京\nA\t\"B\""),
            ("空", ""),
            ("含\t制表符", "🙂"),
        ];
        let t = pairs
            .iter()
            .map(|(f, t)| format!("{}\t{}", quote(f), quote(t)))
            .collect::<Vec<_>>()
            .join("\r\n");
        let rows = parse_table(&t).unwrap();
        for (row, (f, t)) in rows.iter().zip(pairs) {
            assert_eq!(row.field, f);
            assert_eq!(row.text, t);
        }
    }
    #[test]
    fn invalid_input_rejects_entire_paste() {
        for bad in [
            "a\t1\na\t2",
            "a\tb\tmore",
            "a\t1\nwrong",
            "a\t\"bad",
            "a\tb\0",
            "\tbad",
        ] {
            assert!(parse_table(bad).is_err());
        }
        assert!(
            parse_table("a\t1\na\t2")
                .err()
                .unwrap()
                .to_string()
                .contains("第 2 行")
        );
    }
}
