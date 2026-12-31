use super::*;
use desk_core::i18n::tr;

const MAX_CHOICES: usize = 8;

pub(crate) struct QuickOpen {
    input: Field,
    choices: Vec<(Vec<u8>, &'static str)>,
    selected: usize,
}

fn choices(query: &str, library: &Library, keys: &[Vec<u8>]) -> Vec<(Vec<u8>, &'static str)> {
    let mut items = Vec::with_capacity(MAX_CHOICES);
    if !query.is_empty() {
        items.push((query.as_bytes().to_vec(), tr("完整名称直达")));
    }
    let recent = library
        .recent
        .iter()
        .map(|visit| (&visit.item, tr("最近访问")));
    let favorites = library.favorites.iter().map(|item| (item, tr("收藏")));
    let saved = favorites
        .chain(recent)
        .filter_map(|(item, source)| match item {
            Item::Key(key) => Some((key, source)),
            _ => None,
        });
    for (key, source) in saved.chain(keys.iter().map(|k| (k, tr("已加载")))) {
        if (query.is_empty() || std::str::from_utf8(key).is_ok_and(|s| s.contains(query)))
            && !items.iter().any(|(k, _)| k == key)
        {
            items.push((key.clone(), source));
            if items.len() == MAX_CHOICES {
                break;
            }
        }
    }
    items
}

pub(super) const QUICK_OPEN_ICON: &str = "scan-search";

pub(super) fn quick_open_hint() -> &'static str {
    if cfg!(target_os = "macos") {
        tr("快速打开 Key · ⌘P")
    } else {
        tr("快速打开 Key · Ctrl+P")
    }
}

impl Desk {
    pub(crate) fn open_quick(&mut self, w: &mut Window, c: &mut Cx) {
        if self.active.is_none() || self.tab != Tab::Data || self.pending.is_some() {
            return;
        }
        self.reads.jump_from = None;
        self.tools.show_searches = false;
        let field = input("", tr("输入完整 Key，或选择收藏和最近访问"), false, w, c);
        c.subscribe_in(&field, w, |s, field, event: &InputEvent, w, c| {
            if s.quick.as_ref().is_none_or(|q| &q.input != field) {
                return;
            }
            match event {
                InputEvent::Change => {
                    let items = choices(&val(field, c), &s.shelf.library, s.keys.keys());
                    if let Some(q) = &mut s.quick {
                        q.selected = 0;
                        q.choices = items;
                    }
                }
                InputEvent::PressEnter { .. } => {
                    if let Some(q) = &s.quick {
                        s.pick_key(q.selected, w, c);
                    }
                }
                _ => return,
            }
            c.notify();
        })
        .detach();
        field.update(c, |f, c| f.focus(w, c));
        self.quick = Some(QuickOpen {
            input: field,
            choices: choices("", &self.shelf.library, self.keys.keys()),
            selected: 0,
        });
    }
    fn pick_key(&mut self, index: usize, w: &mut Window, c: &mut Cx) {
        let Some((key, _)) = self
            .quick
            .as_ref()
            .and_then(|q| q.choices.get(index))
            .cloned()
        else {
            return;
        };
        self.quick = None;
        w.focus(&self.focus, c);
        self.intent(Intent::Key(key), w, c);
    }
    pub(crate) fn quick_key(&mut self, key: &str, w: &mut Window, c: &mut Cx) -> bool {
        let Some(q) = &mut self.quick else {
            return false;
        };
        let n = q.choices.len().max(1);
        match key {
            "escape" => {
                self.quick = None;
                w.focus(&self.focus, c);
            }
            "up" => q.selected = (q.selected + n - 1) % n,
            "down" => q.selected = (q.selected + 1) % n,
            _ => return false,
        }
        w.prevent_default();
        true
    }
    pub(super) fn quick_view(&self, q: &QuickOpen, c: &mut Cx) -> Div {
        let mut panel = col()
            .w(px(510.))
            .mt(px(86.))
            .rounded_xl()
            .shadow_xl()
            .bg(palette::rgb(PANEL))
            .border_1()
            .border_color(palette::rgb(LINE))
            .p_2()
            .gap_1()
            .on_mouse_down(MouseButton::Left, |_, _, c| c.stop_propagation())
            .child(
                row()
                    .px_2()
                    .py_1()
                    .gap_2()
                    .child(label(tr("快速打开")))
                    .child(spacer())
                    .when_some(self.active.as_ref(), |r, p| {
                        r.child(muted(format!("{}  ·  DB {}", p.name, p.db)).truncate())
                    }),
            )
            .child(
                Input::new(&q.input)
                    .prefix(glyph("search", 15., MUTED))
                    .cleanable(true),
            );
        for (i, (key, source)) in q.choices.iter().enumerate() {
            panel = panel.child(
                clickable(format!("open-item-{i}"), c, move |s, w, c| {
                    s.pick_key(i, w, c)
                })
                .h(px(34.))
                .px_2()
                .gap_2()
                .rounded_md()
                .when(i == q.selected, |r| r.bg(palette::rgb(SELECT)))
                .hover(|r| r.bg(palette::rgb(HOVER)))
                .child(glyph(
                    if *source == tr("收藏") {
                        "star"
                    } else {
                        "key-round"
                    },
                    14.,
                    BLUE,
                ))
                .child(
                    mono(display_key(key))
                        .text_size(px(13.))
                        .flex_1()
                        .truncate(),
                )
                .child(muted(*source)),
            );
        }
        panel = panel.child(
            row()
                .px_2()
                .py_1()
                .child(muted(tr("↑ ↓  选择       ↵  打开       Esc  取消"))),
        );
        col()
            .absolute()
            .inset_0()
            .occlude()
            .items_center()
            .bg(rgba(0x00000048))
            .on_mouse_down(
                MouseButton::Left,
                c.listener(|s, _, w, c| {
                    s.quick = None;
                    w.focus(&s.focus, c);
                    c.stop_propagation();
                    c.notify();
                }),
            )
            .child(panel)
    }
    pub(super) fn refresh_picker(&self, c: &mut Cx) -> Stateful<Div> {
        let seconds = self.page.watch.seconds;
        let paused = seconds > 0 && self.page.watch_paused(c);
        let tint = if paused {
            AMBER
        } else if seconds > 0 {
            BLUE
        } else {
            MUTED
        };
        clickable("refresh-picker", c, |s, _, _| s.refresh_menu = true)
            .px_1()
            .h(px(26.))
            .rounded_md()
            .gap_1()
            .text_size(px(12.))
            .text_color(palette::rgb(tint))
            .hover(|r| r.bg(palette::rgb(HOVER)))
            .when(seconds > 0, |r| {
                r.child(if paused {
                    tr("已暂停").into()
                } else {
                    format!("{seconds}s")
                })
            })
            .child(glyph("chevron-down", 13., tint))
            .tooltip(move |w, c| {
                Tooltip::new(if paused {
                    tr("编辑或筛选时暂停自动刷新")
                } else {
                    tr("自动刷新当前页")
                })
                .build(w, c)
            })
    }
    pub(super) fn refresh_options(&self, c: &mut Cx) -> Div {
        let mut card = col()
            .absolute()
            .top(px(195.))
            .right(px(61.))
            .w(px(166.))
            .p_1()
            .gap_1()
            .rounded_lg()
            .bg(palette::rgb(PANEL))
            .shadow_lg()
            .border_1()
            .border_color(palette::rgb(LINE))
            .on_mouse_down(MouseButton::Left, |_, _, c| c.stop_propagation())
            .child(muted(tr("刷新当前页")).ml_2().mt_1());
        for (interval, title) in [
            (0, tr("手动刷新")),
            (1, tr("每 1 秒")),
            (3, tr("每 3 秒")),
            (5, tr("每 5 秒")),
            (10, tr("每 10 秒")),
        ] {
            let on = self.page.watch.seconds == interval;
            card = card.child(
                clickable(format!("interval-{interval}"), c, move |s, _, _| {
                    s.watch_every(interval)
                })
                .h(px(28.))
                .px_2()
                .rounded_md()
                .when(on, |r| r.bg(palette::rgb(SELECT)))
                .hover(|r| r.bg(palette::rgb(HOVER)))
                .child(title)
                .child(spacer())
                .when(on, |r| r.child(glyph("check", 14., BLUE))),
            );
        }
        div()
            .absolute()
            .inset_0()
            .occlude()
            .on_mouse_down(
                MouseButton::Left,
                c.listener(|s, _, _, c| {
                    s.refresh_menu = false;
                    c.stop_propagation();
                    c.notify();
                }),
            )
            .child(card)
    }
}

#[cfg(test)]
mod tests {
    use super::{Item, Library, choices};
    #[test]
    fn direct_choice_is_literal_and_local_choices_are_unique() {
        let library = Library {
            favorites: vec![
                Item::Key(b"user:1".to_vec()),
                Item::Query("GET hidden".into()),
            ],
            ..Default::default()
        };
        let keys = [b"user:1".to_vec(), b"other".to_vec(), b"user:2".to_vec()];
        let hits = choices("user:", &library, &keys);
        assert_eq!(hits.len(), 3);
        assert_eq!(hits[0].0, b"user:");
        assert_eq!(hits[1].1, "收藏");
        assert_eq!(choices("user:*", &library, &keys)[0].0, b"user:*");
    }
}
