use super::*;
use crate::inspect::{Comparison, Mode as Format, Projection, Source, visible};
use desk_core::i18n::tr;
use desk_core::tf;
use std::collections::HashSet;

impl Page {
    fn snapshot(&self, cx: &App, original: bool) -> Result<Source> {
        let doc = self.doc.as_ref().context(tr("请先打开 Key"))?;
        ensure!(
            self.appending.is_none() && self.new_key.is_none(),
            tr("请先退出添加模式")
        );
        let item = doc.rows.get(self.selected).context(tr("请选择成员"))?;
        let bytes = if let Some(raw) = &item.raw {
            raw.clone()
        } else if original {
            self.original.as_bytes().to_owned()
        } else {
            self.text(cx).into_bytes()
        };
        ensure!(
            !doc.truncated && bytes.len() <= 512 * 1024,
            tr("只支持完整且不超过 512 KiB 的值")
        );
        let mut name = self.title(cx);
        match doc.kind.as_str() {
            "set" => name.push_str(&tf!("  /  成员 {}", "  /  Member {}", self.selected + 1)),
            "zset" => name.push_str(&tf!(
                "  /  {} 的分数",
                "  /  Score for {}",
                preview(&item.field, 60)
            )),
            _ if !item.field.is_empty() => {
                name.push_str(&format!("  /  {}", preview(&item.field, 60)))
            }
            _ => {}
        }
        let tag = if original {
            tr("原值")
        } else if self.dirty(cx) {
            tr("草稿")
        } else {
            tr("当前值")
        };
        Ok(Source {
            title: format!("{tag}  ·  {name}"),
            bytes: bytes.into(),
        })
    }
}

pub(crate) struct Viewer {
    view: Result<Projection>,
    editor: Entity<EditorState>,
    tree: bool,
    closed: HashSet<usize>,
    query: Field,
    visible: Vec<usize>,
    selected: usize,
    message: String,
}
impl Viewer {
    fn refresh(&mut self, cx: &App) {
        if let Ok(p) = &self.view
            && let Ok(t) = &p.tree
        {
            self.visible = visible(t, &self.closed, &val(&self.query, cx));
            if !self.visible.contains(&self.selected) {
                self.selected = self.visible.first().copied().unwrap_or(0);
            }
        }
        self.message.clear();
    }
    fn show_text(&mut self, w: &mut Window, cx: &mut Cx) {
        self.tree = false;
        if let Ok(p) = &self.view {
            self.editor.update(cx, |e, c| {
                e.set_highlighter(
                    if p.format.ends_with("JSON") && p.text.len() <= 131072 {
                        "json"
                    } else {
                        "plaintext"
                    },
                    c,
                );
                e.set_value(p.text.clone(), w, c);
            });
        }
    }
    fn copy(&mut self, part: &str, cx: &mut App) {
        let Ok(p) = &self.view else { return };
        let text = if part == tr("内容") {
            p.text.clone()
        } else {
            let Some(n) = p.tree.as_ref().ok().and_then(|t| t.get(self.selected)) else {
                return;
            };
            if part == tr("路径") {
                n.path.clone()
            } else {
                p.text[n.span.clone()].to_owned()
            }
        };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.message = tf!("已复制{part}", "Copied {part}");
    }
    fn tree_view(&self, cx: &mut Cx) -> Div {
        let mut body = col().flex_1().min_h_0().gap_2();
        let Ok(p) = &self.view else { return body };
        let Ok(tree) = &p.tree else { return body };
        let searching = !val(&self.query, cx).trim().is_empty();
        body = body.child(
            row()
                .gap_2()
                .child(
                    div().flex_1().child(
                        Input::new(&self.query)
                            .cleanable(true)
                            .prefix(glyph("search", 14., MUTED)),
                    ),
                )
                .child(muted(tf!(
                    "{} / {} 项",
                    "{} / {} items",
                    self.visible.len(),
                    tree.len()
                )))
                .when(!searching, |r| {
                    r.child(tool(
                        "tree-expand",
                        "chevrons-up-down",
                        tr("展开全部"),
                        MUTED,
                        cx,
                        |d, _, c| {
                            if let Some(v) = d.viewer() {
                                v.closed.clear();
                                v.refresh(c);
                            }
                        },
                    ))
                    .child(tool(
                        "tree-fold",
                        "chevrons-down-up",
                        tr("折叠子节点"),
                        MUTED,
                        cx,
                        |d, _, c| {
                            if let Some(v) = d.viewer()
                                && let Ok(p) = &v.view
                                && let Ok(t) = &p.tree
                            {
                                v.closed = t
                                    .iter()
                                    .enumerate()
                                    .filter(|(_, n)| n.depth > 0 && n.branch)
                                    .map(|(i, _)| i)
                                    .collect();
                                v.refresh(c);
                            }
                        },
                    ))
                }),
        );
        if self.visible.is_empty() {
            return body.child(muted(tr("没有匹配的路径或值")).p_4());
        }
        let rows =
            uniform_list(
                ("json-inspector", self.query.entity_id()),
                self.visible.len(),
                cx.processor(move |s, range: std::ops::Range<usize>, _, c| {
                    let Some(v) = s.viewer() else { return vec![] };
                    let Ok(p) = &v.view else { return vec![] };
                    let Ok(t) = &p.tree else { return vec![] };
                    range
                        .filter_map(|i| {
                            let id = *v.visible.get(i)?;
                            let n = t.get(id)?;
                            let icon = if v.closed.contains(&id) {
                                "chevron-right"
                            } else {
                                "chevron-down"
                            };
                            let color = if n.branch {
                                MUTED
                            } else if n.value.starts_with('"') {
                                GREEN
                            } else {
                                AMBER
                            };
                            Some(
                                clickable(format!("node-{id}"), c, move |d, _, c| {
                                    if let Some(v) = d.viewer() {
                                        v.selected = id;
                                        if !searching && !v.closed.insert(id) {
                                            v.closed.remove(&id);
                                        }
                                        v.refresh(c);
                                    }
                                })
                                .h(px(29.))
                                .w_full()
                                .gap_2()
                                .pr_3()
                                .pl(px(10.
                                    + if searching {
                                        0.
                                    } else {
                                        n.depth.min(15) as f32 * 16.
                                    }))
                                .when(id == v.selected, |r| r.bg(palette::rgb(SELECT)))
                                .hover(|r| r.bg(palette::rgb(HOVER)))
                                .child(div().w(px(14.)).when(n.branch && !searching, |r| {
                                    r.child(glyph(icon, 13., MUTED))
                                }))
                                .child(
                                    mono(preview(if searching { &n.path } else { &n.name }, 80))
                                        .text_color(palette::rgb(BLUE))
                                        .truncate()
                                        .max_w(relative(0.48)),
                                )
                                .child(
                                    mono(preview(&n.value, 200))
                                        .text_color(palette::rgb(color))
                                        .flex_1()
                                        .truncate(),
                                ),
                            )
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .flex_1()
            .w_full();
        let selected = &tree[self.selected];
        body.child(rows)
            .child(
                row()
                    .gap_2()
                    .child(
                        mono(preview(&selected.path, 200))
                            .flex_1()
                            .truncate()
                            .text_color(palette::rgb(BLUE)),
                    )
                    .child(btn(
                        "copy-pointer",
                        tr("复制路径"),
                        false,
                        cx,
                        |s, _, c| {
                            if let Some(v) = s.viewer() {
                                v.copy(tr("路径"), c)
                            }
                        },
                    ))
                    .child(btn(
                        "copy-leaf",
                        tr("复制节点"),
                        false,
                        cx,
                        |s, _, c| {
                            if let Some(v) = s.viewer() {
                                v.copy(tr("节点"), c)
                            }
                        },
                    )),
            )
            .child(
                col()
                    .id("inspect-preview")
                    .bg(palette::rgb(CODE))
                    .p_2()
                    .rounded_md()
                    .h(px(58.))
                    .overflow_y_scroll()
                    .child(
                        mono(preview(&p.text[selected.span.clone()], 4096)).line_height(px(20.)),
                    ),
            )
    }
    pub(super) fn render(&self, cx: &mut Cx) -> Div {
        let mut bar = row()
            .gap_2()
            .flex_shrink_0()
            .child(
                btn("back-editor", "", false, cx, |s, w, c| {
                    s.page.preview = None;
                    w.focus(&s.focus, c);
                })
                .child(glyph("arrow-left", 14., MUTED))
                .child(tr("返回"))
                .tooltip(|w, c| Tooltip::new(tr("返回原值或草稿 · Esc")).build(w, c)),
            )
            .child(badge(tr("只读"), MUTED));
        let mut body = col().flex_1().min_h_0().gap_2().overflow_hidden();
        match &self.view {
            Err(e) => body.child(bar).child(
                muted(format!("{e:#}"))
                    .text_color(palette::rgb(AMBER))
                    .p_3(),
            ),
            Ok(p) => {
                bar = bar
                    .child(
                        muted(p.format.clone())
                            .truncate()
                            .text_color(palette::rgb(BLUE)),
                    )
                    .child(spacer())
                    .when(p.tree.is_ok(), |r| {
                        r.child(
                            segments()
                                .child(segment(
                                    "view-tree",
                                    tr("结构"),
                                    self.tree,
                                    cx,
                                    |s, w, c| {
                                        w.focus(&s.focus, c);
                                        if let Some(v) = s.viewer() {
                                            v.tree = true;
                                        }
                                    },
                                ))
                                .child(segment(
                                    "view-text",
                                    tr("文本"),
                                    !self.tree,
                                    cx,
                                    |s, w, c| {
                                        w.focus(&s.focus, c);
                                        if let Some(v) = s.viewer() {
                                            v.show_text(w, c);
                                        }
                                    },
                                )),
                        )
                    })
                    .child(tool(
                        "copy-rendered",
                        "copy",
                        tr("复制预览内容"),
                        MUTED,
                        cx,
                        |s, _, c| {
                            if let Some(v) = s.viewer() {
                                v.copy(tr("内容"), c);
                            }
                        },
                    ));
                body = body.child(bar);
                if p.format.ends_with("JSON")
                    && let Err(e) = &p.tree
                {
                    body = body.child(muted(e.to_string()).text_color(palette::rgb(AMBER)));
                }
                if !self.message.is_empty() {
                    body = body.child(muted(&self.message).text_color(palette::rgb(GREEN)));
                }
                if self.tree {
                    body.child(self.tree_view(cx))
                } else {
                    body.child(
                        col()
                            .flex_1()
                            .bg(palette::rgb(CODE))
                            .py_2()
                            .rounded_md()
                            .overflow_hidden()
                            .child(
                                Editor::new(&self.editor)
                                    .appearance(false)
                                    .bordered(false)
                                    .readonly(true)
                                    .h(relative(1.))
                                    .text_size(px(13.))
                                    .line_height(px(22.)),
                            ),
                    )
                }
            }
        }
    }
}

pub(crate) struct DiffView {
    sources: Vec<Source>,
    sides: [usize; 2],
    picking: Option<usize>,
    structured: bool,
    changes: bool,
    data: Comparison,
    selected: usize,
    copied: bool,
}
impl DiffView {
    fn update(&mut self) {
        let [a, b] = self.sides;
        self.data = Comparison::build(
            &self.sources[a].bytes,
            &self.sources[b].bytes,
            self.structured,
        );
        self.filter(self.changes);
        self.picking = None;
        self.copied = false;
    }
    fn filter(&mut self, on: bool) {
        self.changes = on;
        self.data.filter(on);
        self.selected = self.data.visible.first().copied().unwrap_or(0);
    }
    fn source_button(&self, i: usize, cx: &mut Cx) -> Stateful<Div> {
        let src = &self.sources[self.sides[i]];
        let color = if i == 0 { RED } else { GREEN };
        clickable(format!("source-{i}"), cx, move |s, _, _| {
            if let Some(v) = s.diff() {
                v.picking = if v.picking == Some(i) { None } else { Some(i) };
            }
        })
        .flex_1()
        .h(px(38.))
        .gap_2()
        .px_3()
        .bg(palette::rgb(CTRL))
        .rounded_md()
        .hover(|r| r.bg(palette::rgb(HOVER)))
        .child(badge(if i == 0 { "A" } else { "B" }, color))
        .child(mono(&src.title).flex_1().truncate())
        .child(muted(format!("{} B", src.bytes.len())))
        .child(glyph("chevron-down", 14., MUTED))
    }
    fn render(&self, cx: &mut Cx) -> Div {
        let mut body = col().flex_1().gap_3().child(
            row()
                .gap_2()
                .child(self.source_button(0, cx))
                .child(tool(
                    "swap",
                    "arrow-left-right",
                    tr("交换左右"),
                    BLUE,
                    cx,
                    |s, _, _| {
                        if let Some(v) = s.diff() {
                            v.sides.swap(0, 1);
                            v.update();
                        }
                    },
                ))
                .child(self.source_button(1, cx)),
        );
        if let Some(side) = self.picking {
            let mut list = col().id("diff-pick").overflow_y_scroll().flex_1().gap_1();
            for (i, src) in self.sources.iter().enumerate() {
                list = list.child(
                    clickable(format!("choose-{i}"), cx, move |s, _, _| {
                        if let Some(v) = s.diff() {
                            v.sides[side] = i;
                            v.update();
                        }
                    })
                    .px_3()
                    .gap_2()
                    .h(px(36.))
                    .rounded_md()
                    .when(self.sides[side] == i, |r| r.bg(palette::rgb(SELECT)))
                    .hover(|r| r.bg(palette::rgb(HOVER)))
                    .child(mono(&src.title).flex_1().truncate())
                    .child(muted(format!("{} B", src.bytes.len()))),
                );
            }
            return body
                .child(muted(tr(
                    "选择版本、固定快照或其他标签页的值。完整加载的文本集合也可选择整份原值。",
                )))
                .child(list);
        }
        let d = &self.data;
        body = body
            .child(
                row()
                    .gap_2()
                    .child(
                        segments()
                            .child(segment(
                                "auto-diff",
                                tr("智能"),
                                self.structured,
                                cx,
                                |s, _, _| {
                                    if let Some(v) = s.diff() {
                                        v.structured = true;
                                        v.update();
                                    }
                                },
                            ))
                            .child(segment(
                                "line-diff",
                                tr("逐行"),
                                !self.structured,
                                cx,
                                |s, _, _| {
                                    if let Some(v) = s.diff() {
                                        v.structured = false;
                                        v.update();
                                    }
                                },
                            )),
                    )
                    .child(badge(d.kind, BLUE))
                    .child(muted(&d.summary))
                    .child(spacer())
                    .child(
                        segments()
                            .child(segment(
                                "differences",
                                tr("仅差异"),
                                self.changes,
                                cx,
                                |s, _, _| {
                                    if let Some(v) = s.diff() {
                                        v.filter(true);
                                    }
                                },
                            ))
                            .child(segment(
                                "full-diff",
                                tr("全部"),
                                !self.changes,
                                cx,
                                |s, _, _| {
                                    if let Some(v) = s.diff() {
                                        v.filter(false);
                                    }
                                },
                            )),
                    )
                    .when(!d.summary.is_empty(), |r| {
                        r.child(btn(
                            "copy-diff",
                            if self.copied {
                                tr("已复制")
                            } else {
                                tr("复制差异")
                            },
                            false,
                            cx,
                            |s, _, c| {
                                if let Some(v) = s.diff() {
                                    let [a, b] = v.sides;
                                    c.write_to_clipboard(ClipboardItem::new_string(
                                        v.data.report(&v.sources[a].title, &v.sources[b].title),
                                    ));
                                    v.copied = true;
                                }
                            },
                        ))
                    }),
            )
            .when(!d.notice.is_empty(), |r| {
                r.child(muted(&d.notice).text_color(palette::rgb(AMBER)))
            });
        if d.visible.is_empty() {
            let [a, b] = self.sides;
            let msg = if d.summary.is_empty() {
                tr("无法完成对比")
            } else if self.sources[a].bytes == self.sources[b].bytes {
                tr("两侧内容完全一致")
            } else {
                tr("各路径的值一致，可切换到逐行查看原文差异")
            };
            return body.child(
                col()
                    .flex_1()
                    .justify_center()
                    .items_center()
                    .gap_3()
                    .child(glyph("git-compare", 24., BLUE))
                    .child(label(msg))
                    .child(muted(tr(
                        "点击上方 A / B 选择不同版本，或打开更多 Key 后再对比。",
                    ))),
            );
        }
        let rows = uniform_list(
            "diff-table",
            d.visible.len(),
            cx.processor(|s, range: std::ops::Range<usize>, _, c| {
                let Some(v) = s.diff() else { return vec![] };
                range
                    .filter_map(|i| {
                        let idx = *v.data.visible.get(i)?;
                        let pair = v.data.rows.get(idx)?;
                        let mut line = clickable(format!("pair-{idx}"), c, move |s, _, _| {
                            if let Some(v) = s.diff() {
                                v.selected = idx
                            }
                        })
                        .w_full()
                        .h(px(31.))
                        .gap(px(1.))
                        .border_1()
                        .border_color(palette::rgb(if idx == v.selected { BLUE } else { PANEL }))
                        .hover(|r| r.border_color(palette::rgb(MUTED)));
                        for (side, color, sign) in
                            [(&pair.left, RED, "−"), (&pair.right, GREEN, "+")]
                        {
                            let mut cell = row()
                                .flex_1()
                                .h_full()
                                .px_2()
                                .gap_2()
                                .bg(palette::rgb(CODE))
                                .overflow_hidden();
                            if let Some((key, value)) = side {
                                let changed = pair.changed();
                                cell = cell
                                    .when(changed, |r| r.bg(rgba((color << 8) | 0x16)))
                                    .child(
                                        mono(if changed { sign } else { " " })
                                            .text_color(palette::rgb(color)),
                                    )
                                    .child(
                                        mono(preview(key, 100))
                                            .max_w(relative(0.52))
                                            .truncate()
                                            .text_size(px(12.))
                                            .text_color(palette::rgb(MUTED)),
                                    )
                                    .child(
                                        mono(preview(
                                            &value
                                                .chars()
                                                .take(160)
                                                .collect::<String>()
                                                .replace('\r', "␍")
                                                .replace('\n', "↵"),
                                            130,
                                        ))
                                        .flex_1()
                                        .truncate()
                                        .text_color(palette::rgb(if changed { color } else { FG })),
                                    );
                            }
                            line = line.child(cell);
                        }
                        Some(line)
                    })
                    .collect::<Vec<_>>()
            }),
        )
        .flex_1()
        .w_full();
        let selected = &d.rows[self.selected];
        let mut detail = row().gap_2().h(px(134.));
        for (name, side) in [("left", &selected.left), ("right", &selected.right)] {
            let mut panel = col()
                .flex_1()
                .bg(palette::rgb(CODE))
                .h_full()
                .rounded_md()
                .p_3()
                .gap_2();
            if let Some((k, v)) = side {
                let val = v.clone();
                panel = panel
                    .child(
                        row()
                            .gap_2()
                            .child(muted(preview(k, 200)).truncate().flex_1())
                            .child(tool(
                                name,
                                "copy",
                                tr("复制该值"),
                                BLUE,
                                cx,
                                move |_, _, c| {
                                    c.write_to_clipboard(ClipboardItem::new_string(val.clone()))
                                },
                            )),
                    )
                    .child(
                        col()
                            .id(SharedString::from(format!(
                                "detail-{name}-{}",
                                self.selected
                            )))
                            .flex_1()
                            .overflow_y_scroll()
                            .child(
                                mono(v.replace('\r', "␍").replace('\n', "↵")).line_height(px(20.)),
                            ),
                    );
            } else {
                panel = panel.child(muted(tr("此侧不存在")));
            }
            detail = detail.child(panel);
        }
        body.child(rows).child(detail)
    }
}

impl Desk {
    fn viewer(&mut self) -> Option<&mut Viewer> {
        self.page.preview.as_deref_mut()
    }
    fn diff(&mut self) -> Option<&mut DiffView> {
        self.inspector.as_mut()
    }
    pub(crate) fn preview_value(&mut self, mode: Format, w: &mut Window, cx: &mut Cx) {
        let src = match self.page.snapshot(cx, false) {
            Ok(src) => src,
            Err(e) => return self.fail(e.to_string()),
        };
        let query = input("", tr("搜索 JSON 路径或值"), false, w, cx);
        cx.subscribe(&query, |s, field, e: &InputEvent, c| {
            if matches!(e, InputEvent::Change)
                && let Some(v) = s.viewer()
                && v.query == field
            {
                v.refresh(c);
                c.notify();
            }
        })
        .detach();
        let view = Projection::build(&src.bytes, mode);
        let tree = view.as_ref().is_ok_and(|p| p.tree.is_ok());
        let mut v = Viewer {
            view,
            tree,
            editor: value_editor(w, cx),
            closed: HashSet::new(),
            query,
            visible: vec![],
            selected: 0,
            message: String::new(),
        };
        if tree {
            v.refresh(cx);
        } else {
            v.show_text(w, cx);
        }
        w.focus(&self.focus, cx);
        self.page.preview = Some(Box::new(v));
    }
    pub(crate) fn pin_value(&mut self, cx: &App) {
        match self.page.snapshot(cx, false) {
            Ok(mut src) => {
                src.title = tf!("已固定  ·  {}", "Pinned  ·  {}", src.title);
                self.pinned = Some(src);
                self.note(tr("已固定当前值，可从其他值的更多菜单发起对比"));
            }
            Err(e) => self.fail(e.to_string()),
        }
    }
    pub(crate) fn compare_value(&mut self, w: &mut Window, cx: &mut Cx) {
        let current = match self.page.snapshot(cx, false) {
            Ok(src) => src,
            Err(e) => return self.fail(e.to_string()),
        };
        w.focus(&self.focus, cx);

        let Ok(original) = self.page.snapshot(cx, true) else {
            return self.fail(tr("原值太大，无法完整对比"));
        };
        let changed = current.bytes != original.bytes;
        let mut sources = vec![current, original];
        if let Some(latest) = &self.page.conflict
            && latest.len() <= 512 * 1024
        {
            sources.push(Source {
                title: tf!(
                    "冲突时返回  ·  {}",
                    "At conflict  ·  {}",
                    self.page.title(cx)
                ),
                bytes: latest.as_bytes().into(),
            });
        }
        if let Some(pin) = &self.pinned {
            sources.push(pin.clone());
        }
        let preferred = sources.len() > 2 && (self.page.conflict.is_some() || !changed);
        sources.extend(
            self.background
                .values()
                .rev()
                .filter_map(|p| p.snapshot(cx, false).ok()),
        );
        let other = if preferred || (!changed && sources.len() > 2) {
            2
        } else {
            1
        };
        let mut sides = [other, 0];
        let mut whole = None;
        for p in std::iter::once(&self.page).chain(self.background.values().rev()) {
            if p.appending.is_some() {
                continue;
            }
            let Some(doc) = &p.doc else { continue };
            let Some(bytes) = crate::inspect::collection(doc) else {
                continue;
            };
            if p.id == self.page.id {
                whole = Some((doc.kind.as_str(), sources.len()));
            } else if !changed
                && !preferred
                && let Some((kind, idx)) = whole
                && doc.kind == kind
            {
                sides = [sources.len(), idx];
                whole = None;
            }
            sources.push(Source {
                title: tf!(
                    "整份原值 · {}  /  {}  ·  {} 项",
                    "Full original · {}  /  {}  ·  {} items",
                    p.title(cx),
                    doc.kind.to_uppercase(),
                    doc.rows.len()
                ),
                bytes: bytes.into(),
            });
        }
        let mut v = DiffView {
            sources,
            sides,
            picking: None,
            structured: true,
            changes: true,
            data: Comparison::default(),
            selected: 0,
            copied: false,
        };
        v.update();
        self.inspector = Some(v);
    }
    pub(super) fn inspector_view(&self, inspect: &Inspector, cx: &mut Cx) -> Div {
        let (icon, title, body) = ("git-compare", tr("数据对比"), inspect.render(cx));
        let pinned = self.pinned.is_some();
        col()
            .absolute()
            .inset_0()
            .occlude()
            .capture_action(
                cx.listener(|s, _: &gpui_kit::component::input::Escape, w, c| {
                    s.inspector = None;
                    w.focus(&s.focus, c);
                    c.stop_propagation();
                    c.notify();
                }),
            )
            .bg(rgba(0x060a12b0))
            .justify_center()
            .items_center()
            .child(
                col()
                    .w(relative(0.88))
                    .h(relative(0.86))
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
                            .child(glyph(icon, 20., BLUE))
                            .child(heading(title))
                            .when_some(self.active.as_ref(), |r, p| {
                                r.child(muted(format!("{}  /  DB {}", p.name, p.db)).truncate())
                            })
                            .child(spacer())
                            .when(pinned, |r| {
                                r.child(btn(
                                    "clear-pin",
                                    tr("取消固定"),
                                    false,
                                    cx,
                                    |d, w, c| {
                                        d.pinned = None;
                                        d.compare_value(w, c);
                                    },
                                ))
                            })
                            .child(tool(
                                "close-inspect",
                                "x",
                                tr("关闭 Esc"),
                                MUTED,
                                cx,
                                |d, w, c| {
                                    d.inspector = None;
                                    w.focus(&d.focus, c);
                                },
                            )),
                    )
                    .child(body),
            )
    }
}
