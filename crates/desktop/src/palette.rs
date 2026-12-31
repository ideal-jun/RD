//! One app-wide appearance. GPUI paints the custom controls and highlighting
//! on the UI thread, including callbacks without an App parameter.
use super::*;
use desk_core::i18n::tr;
use desk_core::tf;
use std::cell::Cell;
thread_local! {static LIGHT: Cell<bool>=const{Cell::new(false)};}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Choice {
    Dark,
    Light,
    System,
}
impl Choice {
    pub fn load(store: Option<&Store>) -> Self {
        match store.and_then(|db| db.theme().ok().flatten()).as_deref() {
            Some("system") => Self::System,
            Some("light") => Self::Light,
            _ => Self::Dark,
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Self::Dark => "dark",
            Self::Light => "light",
            Self::System => "system",
        }
    }
    pub fn icon(self) -> &'static str {
        match self {
            Self::Dark => "moon",
            Self::Light => "sun",
            Self::System => "monitor",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Dark => tr("深色"),
            Self::Light => tr("浅色"),
            Self::System => tr("跟随系统"),
        }
    }
    pub fn apply(self, w: &mut Window, c: &mut Cx) {
        let mode = match self {
            Self::Dark => ThemeMode::Dark,
            Self::Light => ThemeMode::Light,
            Self::System => w.appearance().into(),
        };
        LIGHT.set(!mode.is_dark());
        Theme::change(mode, Some(w), c);
        views::apply_theme(c);
        c.notify();
    }
}
pub fn rgb(dark: u32) -> gpui_kit::Rgba {
    gpui_kit::rgb(if LIGHT.get() { light(dark) } else { dark })
}
fn light(dark: u32) -> u32 {
    use crate::views::*;
    match dark {
        BG => 0xffffff,
        BRAND => 0xc63f34,
        PICK => 0xffe9e4,
        RAIL_FG => 0x505b6d,
        RAIL_HOVER => 0xdfe4ed,
        RAIL_SELECTED => light(PICK),
        RAIL_ACCENT => 0xaf3027,
        CODE => 0xffffff,
        PANEL | 0x222630 => 0xffffff,
        SIDE => 0xf6f7f9,
        CTRL => 0xf2f3f6,
        HOVER | 0x343b49 | 0x242934 | 0x292e39 | 0x344361 => 0xeceff4,
        LINE | 0x303541 => 0xc7d2e2,
        EDGE => 0xe4e7ec,
        SELECT | 0x324a72 => 0xddeaff,
        0x1c212d => 0xf2f6fd,
        FG | 0xf5f8ff => 0x202631,
        MUTED | 0x69758b | 0x738099 | 0x69768f => 0x626c7e,
        BLUE | 0x91c2ff | 0x80aaff | 0x80a9ff => 0x235ac2,
        RED | 0xff7373 => 0xc22e44,
        AMBER | 0xffbd83 => 0x98520a,
        GREEN | 0x83dbaf => 0x067352,
        0x6dd5e9 => 0x0a6980,
        0xbfd981 => 0x48691b,
        0xc3a6ff | 0xcaa8fa => 0x7844a9,
        0xfa97bd => 0xa52360,
        0x46272e => 0xffe0e4,
        0x434b5b => 0xa8b4c6,
        0xc5cbd6 => 0xffffff,
        0x94a7c5 | 0xaab3c7 | 0xabb6ca | 0xb3bbca | 0xb6bfd1 | 0xb9c2d1 | 0xbac2d1 | 0xbac3d3
        | 0xbdc9e0 | 0xbfc7d7 | 0xc7cedc | 0xc8d1e1 => 0x394961,
        _ => dark,
    }
}
impl Desk {
    pub fn change_theme(&mut self, choice: Choice, w: &mut Window, c: &mut Cx) {
        self.top_menu = None;
        self.theme = choice;
        choice.apply(w, c);
        if let Some(db) = &self.store
            && let Err(e) = db.set_theme(choice.key())
        {
            self.storage_error = Some(tf!("主题未保存 · {e}", "Theme not saved · {e}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::light;
    use crate::views::{AMBER, BG, BLUE, CODE, FG, GREEN, MUTED, PANEL, RED, SIDE};

    fn luminance(color: u32) -> f64 {
        let channel = |shift: u32| {
            let v = ((color >> shift) & 255) as f64 / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * channel(16) + 0.7152 * channel(8) + 0.0722 * channel(0)
    }

    #[test]
    fn rail_icons_stay_readable_on_workspace_background() {
        use crate::views::{RAIL_ACCENT, RAIL_FG, RAIL_HOVER, RAIL_SELECTED};
        assert!(luminance(light(BG)) > 0.8);
        assert!(luminance(BG) < 0.1);
        for (bg, fg) in [
            (BG, RAIL_FG),
            (RAIL_HOVER, RAIL_FG),
            (RAIL_SELECTED, FG),
            (RAIL_SELECTED, RAIL_ACCENT),
        ] {
            assert!((luminance(fg) + 0.05) / (luminance(bg) + 0.05) >= 4.5);
            assert!((luminance(light(bg)) + 0.05) / (luminance(light(fg)) + 0.05) >= 4.5);
        }
    }

    #[test]
    fn foreground_and_status_colors_remain_legible() {
        for bg in [BG, CODE, PANEL, SIDE] {
            for fg in [FG, MUTED, BLUE, GREEN, RED, AMBER] {
                for (a, b) in [(bg, fg), (light(bg), light(fg))] {
                    let (x, y) = (luminance(a), luminance(b));
                    let contrast = (x.max(y) + 0.05) / (x.min(y) + 0.05);
                    assert!(contrast >= 4.5, "{a:06x} / {b:06x} contrast {contrast}");
                }
            }
        }
    }
}
