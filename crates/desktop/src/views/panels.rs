use super::*;
use gpui_kit::component::resizable::{ResizableState, h_resizable, resizable_panel, v_resizable};

const KEYS: Pixels = px(322.);
const MIN_KEYS: Pixels = px(236.);
const MIN_WORKSPACE: Pixels = px(428.);

// Retain the user's split when returning from Home or another tool.
pub struct PanelWidths {
    stack: Entity<ResizableState>,
    keys: Entity<ResizableState>,
}

impl PanelWidths {
    pub fn compact(&self, cx: &App) -> bool {
        self.keys
            .read(cx)
            .sizes()
            .get(1)
            .is_some_and(|width| *width < px(552.))
    }

    pub fn new(cx: &mut App) -> Self {
        Self {
            stack: cx.new(|_| ResizableState::default()),
            keys: cx.new(|_| ResizableState::default()),
        }
    }
}

fn max_key_width(width: Pixels) -> Pixels {
    (width - MIN_WORKSPACE).clamp(MIN_KEYS, px(520.))
}

// A fast drag can finish before a second mouse-move reaches GPUI. The split
// ends at the window's right edge, so use the release position in group coordinates.
fn finish_resize(group: &Entity<ResizableState>, window: &mut Window, cx: &mut App) {
    let state = group.read(cx);
    let left = window.viewport_size().width - state.container_size();
    let width = window.mouse_position().x - left;
    if state.sizes().first() != Some(&width) {
        group.update(cx, |s, cx| s.resize_panel(0, width, window, cx));
    }
}

impl Desk {
    pub(super) fn panels(&self, width: Pixels, cx: &mut Cx) -> Div {
        let workspace = self.workspace(cx);
        let panel = div().min_h_0().flex_1();
        if self.tab != Tab::Data || self.active.is_none() {
            return panel.child(workspace);
        }
        let split = h_resizable("key-split")
            .with_state(&self.widths.keys)
            .on_resize(finish_resize)
            .child(
                resizable_panel()
                    .size(KEYS)
                    .size_range(MIN_KEYS..max_key_width(width))
                    .fixed()
                    .child(self.key_list(cx)),
            )
            .child(
                resizable_panel()
                    .size_range(MIN_WORKSPACE..Pixels::MAX)
                    .child(workspace),
            );
        let browser = col()
            .size_full()
            .relative()
            .child(self.key_search(cx))
            .child(div().flex_1().min_h_0().child(split))
            .when(
                self.tools.show_searches
                    && self.shelf.section == library::Section::Keys
                    && !self.shelf.library.searches.is_empty(),
                |r| r.child(self.recent_patterns(cx)),
            );
        let Some(dock) = self.dock else {
            return panel.child(browser);
        };
        panel.child(
            v_resizable("workspace-stack")
                .with_state(&self.widths.stack)
                .child(
                    resizable_panel()
                        .size_range(px(335.)..Pixels::MAX)
                        .child(browser),
                )
                .child(
                    resizable_panel()
                        .size(px(185.))
                        .size_range(px(145.)..px(480.))
                        .fixed()
                        .child(self.dock_view(dock, cx)),
                ),
        )
    }
    fn show_dock(&mut self, dock: Option<Dock>, w: &mut Window, c: &mut Cx) {
        self.completion = None;
        self.tools.show_searches = false;
        self.tab = Tab::Data;
        self.dock = dock;
        w.focus(&self.focus, c);
        match dock {
            Some(Dock::Console) => self.console_mode(false, w, c),
            Some(Dock::Journal) => self.load_history(),
            None => {}
        }
    }
    pub(super) fn dock_button(&self, dock: Dock, cx: &mut Cx) -> Stateful<Div> {
        let (icon, title, tab) = match dock {
            Dock::Console => ("square-terminal", tr("控制台"), Tab::Console),
            Dock::Journal => ("rotate-ccw-clock", tr("操作记录"), Tab::Journal),
        };
        let on = self.tab == Tab::Data && self.dock == Some(dock);
        clickable(format!("dock-{icon}"), cx, move |s, w, c| {
            s.show_dock((!on).then_some(dock), w, c)
        })
        .h(px(26.))
        .gap_1()
        .px_2()
        .rounded_md()
        .flex_shrink_0()
        .when(on || self.tab == tab, |r| {
            r.bg(palette::rgb(SELECT)).text_color(palette::rgb(BLUE))
        })
        .hover(|r| r.bg(palette::rgb(HOVER)))
        .child(glyph(
            if self.tab == tab { "minimize-2" } else { icon },
            14.,
            if on { BLUE } else { MUTED },
        ))
        .child(title)
    }
    fn dock_view(&self, dock: Dock, cx: &mut Cx) -> Div {
        let console = dock == Dock::Console;
        let header = row()
            .h(px(33.))
            .px_2()
            .gap_1()
            .flex_shrink_0()
            .bg(palette::rgb(SIDE))
            .child(glyph(
                if console {
                    "square-terminal"
                } else {
                    "rotate-ccw-clock"
                },
                15.,
                MUTED,
            ))
            .child(
                label(if console {
                    tr("控制台")
                } else {
                    tr("操作记录")
                })
                .text_size(px(12.)),
            )
            .child(spacer())
            .when(!console, |r| {
                r.child(tool(
                    "dock-refresh",
                    "refresh-cw",
                    tr("刷新操作记录"),
                    MUTED,
                    cx,
                    |s, _, _| s.load_history(),
                ))
            })
            .when(console, |r| {
                r.child(
                    clickable("dock-script", cx, |s, w, c| {
                        s.tab = Tab::Console;
                        s.console_mode(true, w, c)
                    })
                    .child(muted(tr("多行脚本")))
                    .px_2()
                    .hover(|r| r.bg(palette::rgb(HOVER))),
                )
                .child(tool(
                    "dock-clear",
                    "eraser",
                    tr("清空结果"),
                    MUTED,
                    cx,
                    |s, w, c| {
                        s.console.result = None;
                        s.console.output = value_editor(w, c)
                    },
                ))
            })
            .child(tool(
                "dock-max",
                "maximize-2",
                if desk_core::i18n::is_english() {
                    "Maximize"
                } else {
                    "最大化"
                },
                MUTED,
                cx,
                move |s, w, c| {
                    if console {
                        s.tab = Tab::Console;
                        s.console_mode(false, w, c)
                    } else {
                        s.tab = Tab::Journal;
                        s.load_history();
                        w.focus(&s.focus, c)
                    }
                },
            ))
            .child(tool(
                "dock-close",
                "x",
                tr("关闭"),
                MUTED,
                cx,
                |s, w, c| s.show_dock(None, w, c),
            ));
        col()
            .size_full()
            .overflow_hidden()
            .child(header)
            .child(if console {
                self.dock_console(cx)
            } else {
                self.dock_history(cx)
            })
    }
}
#[cfg(test)]
mod tests {
    use super::{KEYS, MIN_WORKSPACE, max_key_width, px};
    #[test]
    fn key_pane_reserves_space_for_the_editor() {
        for w in [940., 1216., 1920.] {
            let width = px(w);
            let max = max_key_width(width);
            assert!(KEYS <= max && max <= px(520.));
            assert!(width - max >= MIN_WORKSPACE);
        }
    }
}
