use super::*;
use gpui_kit::component::resizable::{ResizableState, h_resizable, resizable_panel};

const KEYS: Pixels = px(294.);
const MIN_KEYS: Pixels = px(236.);
const MIN_WORKSPACE: Pixels = px(428.);

// Retain the user's split when returning from Home or another tool.
pub struct PanelWidths {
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
        panel.child(
            h_resizable("key-split")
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
                ),
        )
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
