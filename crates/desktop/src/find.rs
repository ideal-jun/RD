//! A local search over the text actually displayed, including formatted JSON.
use super::*;
use crate::views::*;
use desk_core::i18n::tr;
use desk_core::tf;
use gpui_kit::component::input::{Enter, Escape, Replace, Search};

pub struct Find {
    query: Field,
    replacement: Field,
}

// Avoid expanding a one-character match into an unbounded clipboard payload.
// One editor replacement also makes Replace All a single undo step.
fn replace_all(text: &str, needle: &str, replacement: &str) -> Result<(String, usize)> {
    ensure!(!needle.is_empty(), tr("请先输入查找内容"));
    let count = text.matches(needle).count();
    ensure!(count > 0, tr("未找到匹配项"));
    ensure!(
        text.len()
            .saturating_add(count.saturating_mul(replacement.len().saturating_sub(needle.len())))
            <= 8 * 1024 * 1024,
        tr("替换后内容超过 8 MiB，请减少替换范围")
    );
    Ok((text.replace(needle, replacement), count))
}

impl Page {
    pub fn can_find(&self) -> bool {
        self.grid.is_none()
            && self.preview.is_none()
            && self.inline.is_none()
            && self.appending.is_none()
            && self.new_key.is_none()
            && self.doc.as_ref().is_some_and(|d| {
                matches!(d.kind.as_str(), "string" | "hash" | "list" | "json")
                    && !d.truncated
                    && d.rows.get(self.selected).is_some_and(|r| !r.binary)
            })
    }
    pub fn clear_find(&mut self, cx: &mut App) {
        if self.find.take().is_some() {
            self.editor.update(cx, |e, c| e.close_search(c));
        }
    }
}
impl Desk {
    pub fn open_find(&mut self, w: &mut Window, cx: &mut Cx) {
        if !self.page.can_find() || self.pending.is_some() {
            return;
        }
        self.cancel_observation();
        self.page.hash_expanded = true;
        if self.page.find.is_none() {
            let editor = self.page.editor.read(cx);
            let selected = editor
                .value()
                .get(editor.selected_range())
                .filter(|t| !t.contains(['\n', '\r']) && t.len() <= 4096)
                .unwrap_or_default()
                .to_string();
            let query = input(&selected, tr("查找文本"), false, w, cx);
            let replacement = input("", tr("替换为"), false, w, cx);
            cx.subscribe(&query, |s, field, event: &InputEvent, c| {
                if matches!(event, InputEvent::Change)
                    && s.page.find.as_ref().is_some_and(|f| f.query == field)
                {
                    let text = val(&field, c);
                    s.page
                        .editor
                        .update(c, |ed, c| ed.set_search_query(text, false, c));
                    c.notify();
                }
            })
            .detach();
            self.page
                .editor
                .update(cx, |ed, c| ed.set_search_query(selected, false, c));
            self.page.find = Some(Find { query, replacement });
        }
        if let Some(bar) = &self.page.find {
            bar.query.update(cx, |f, c| {
                f.focus(w, c);
                f.set_selected_range(0..f.value().len(), c);
            });
        }
    }
    fn close_find(&mut self, w: &mut Window, cx: &mut Cx) {
        self.page.clear_find(cx);
        self.page.editor.update(cx, |e, c| e.focus(w, c));
    }
    fn step_match(&mut self, previous: bool, cx: &mut Cx) {
        self.page.editor.update(cx, |ed, c| {
            if previous {
                ed.previous_search_match(c);
            } else {
                ed.next_search_match(c);
            }
        });
    }
    fn replace_match(&mut self, all: bool, w: &mut Window, cx: &mut Cx) {
        if self.locked || self.pending.is_some() || !self.page.can_find() {
            self.fail(tr("请先解锁或等待保存完成"));
            return;
        }
        let Some(f) = &self.page.find else { return };
        let (query, replacement) = (val(&f.query, cx), val(&f.replacement, cx));
        if query.is_empty() || query == replacement {
            self.fail(tr("查找内容不能为空，替换内容需与原文不同"));
            return;
        }
        let count = self.page.editor.update(cx, |ed, c| -> Result<usize> {
            ensure!(ed.is_replaceable(), tr("当前内容只读"));
            ed.set_search_query(query.clone(), false, c);
            let n = if all {
                let text = ed.value().to_string();
                let (new, n) = replace_all(&text, &query, &replacement)?;
                ed.set_selected_range(0..text.len(), c);
                ed.replace(new, w, c);
                n
            } else {
                ensure!(
                    ed.text().len().saturating_add(replacement.len()) <= 8 * 1024 * 1024,
                    tr("替换后内容过大")
                );
                ensure!(
                    ed.replace_current_search_match(&replacement, w, c),
                    tr("未找到匹配项")
                );
                1
            };
            ed.focus(w, c);
            Ok(n)
        });
        match count {
            Ok(n) => {
                self.page.analyze(cx);
                self.note(tf!(
                    "已替换 {n} 处，可撤销，保存后生效",
                    "Replaced {n} matches. Undo or save to apply."
                ));
            }
            Err(e) => self.fail(e.to_string()),
        }
    }
    pub fn find_key(
        &mut self,
        key: &str,
        primary: bool,
        shift: bool,
        w: &mut Window,
        cx: &mut Cx,
    ) -> bool {
        if !self.page.can_find() {
            return false;
        }
        if primary && key == "f" && !shift {
            self.open_find(w, cx);
            return true;
        }
        let Some(f) = &self.page.find else {
            return false;
        };
        match key {
            "escape" => self.close_find(w, cx),
            "g" if primary => self.step_match(shift, cx),
            "enter" if f.query.focus_handle(cx).is_focused(w) => self.step_match(shift, cx),
            "enter" if f.replacement.focus_handle(cx).is_focused(w) => {
                self.replace_match(false, w, cx)
            }
            _ => return false,
        }
        true
    }
    pub fn find_actions(&self, pane: Div, cx: &mut Cx) -> Div {
        if !self.page.can_find()
            || self.confirm.is_some()
            || self.dialog.is_some()
            || self.tools.sheet.is_some()
        {
            return pane;
        }
        pane.capture_action(cx.listener(|s, _: &Search, w, c| {
            c.stop_propagation();
            s.open_find(w, c);
            c.notify();
        }))
        .capture_action(cx.listener(|s, _: &Replace, w, c| {
            c.stop_propagation();
            s.open_find(w, c);
            c.notify();
        }))
        .when(self.page.find.is_some(), |p| {
            p.capture_action(cx.listener(|s, _: &Escape, w, c| {
                c.stop_propagation();
                s.close_find(w, c);
                c.notify();
            }))
        })
    }
    pub fn find_bar(&self, bar: &Find, cx: &mut Cx) -> Div {
        let count = self.page.editor.read(cx).search_session().matcher.label();
        let can_replace = !self.locked && self.pending.is_none();
        let find = row()
            .gap_1()
            .min_w_0()
            .flex_1()
            .child(
                div().min_w_0().flex_1().child(
                    Input::new(&bar.query)
                        .prefix(glyph("search", 13., MUTED))
                        .text_size(px(12.)),
                ),
            )
            .child(muted(count).text_size(px(11.)))
            .child(tool(
                "prev-match",
                "chevron-up",
                tr("上一处 · Shift Enter"),
                MUTED,
                cx,
                |s, _, c| s.step_match(true, c),
            ))
            .child(tool(
                "next-match",
                "chevron-down",
                tr("下一处 · Enter"),
                MUTED,
                cx,
                |s, _, c| s.step_match(false, c),
            ));
        let replace = row()
            .gap_1()
            .min_w_0()
            .flex_1()
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .child(Input::new(&bar.replacement).text_size(px(12.))),
            )
            .child(
                btn("replace-one", tr("替换"), false, cx, |s, w, c| {
                    s.replace_match(false, w, c)
                })
                .px_2(),
            )
            .child(
                btn("replace-all", tr("全部替换"), false, cx, |s, w, c| {
                    s.replace_match(true, w, c)
                })
                .px_2(),
            );
        let close = tool(
            "close-find",
            "x",
            tr("关闭查找 · Esc"),
            MUTED,
            cx,
            |s, w, c| s.close_find(w, c),
        );
        let bar = if self.widths.compact(cx) && can_replace {
            col()
                .flex_shrink_0()
                .gap_1()
                .child(row().child(find).child(close))
                .child(row().child(replace))
        } else {
            row()
                .flex_shrink_0()
                .gap_2()
                .child(find)
                .when(can_replace, |r| r.child(replace))
                .child(close)
        };
        bar.capture_action(cx.listener(|s, action: &Enter, w, c| {
            let Some(f) = &s.page.find else { return };
            let field = if f.query.focus_handle(c).is_focused(w) {
                &f.query
            } else {
                &f.replacement
            };
            if field.update(c, |ed, c| ed.marked_text_range(w, c).is_some()) {
                return;
            }
            if s.find_key("enter", false, action.shift, w, c) {
                c.stop_propagation();
                w.prevent_default();
                c.notify();
            }
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::replace_all;
    #[test]
    fn replacement_is_literal_unicode_and_non_recursive() {
        assert_eq!(
            replace_all("你🙂.你🙂", "你🙂", "你🙂!").unwrap(),
            ("你🙂!.你🙂!".into(), 2)
        );
        assert_eq!(replace_all("a.b.", ".", "").unwrap(), ("ab".into(), 2));
        assert!(replace_all("abc", "", "new").is_err());
        assert!(replace_all("abc", "A", "new").is_err());
        assert!(replace_all(&"x".repeat(3000), "x", &"y".repeat(3000)).is_err());
    }
}
