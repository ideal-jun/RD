//! Locale changes repaint the existing window. Sessions and drafts stay intact.
use super::*;
use desk_core::i18n;

pub(super) struct Language;
impl Global for Language {}

impl Language {
    pub(super) fn apply(english: bool, cx: &mut App) {
        i18n::set_english(english);
        gpui_kit::component::set_locale(if english { "en" } else { "zh-CN" });
        cx.set_global(Self);
    }
}

// GPUI stores placeholders in the input entity. Observe the language there so
// hidden tabs and dynamically added rows update too, without resetting values.
macro_rules! watch_hint {
    ($cx:ident, $window:ident, $kind:ty) => {
        $cx.observe_global_in::<crate::language::Language>($window, |field: &mut $kind, w, c| {
            if let Some(hint) = desk_core::i18n::placeholder(field.presentation().placeholder()) {
                field.set_placeholder(hint, w, c);
            }
        })
        .detach();
    };
}
pub(crate) use watch_hint;

impl Desk {
    pub(super) fn switch_language(&mut self, _: &mut Window, cx: &mut Cx) {
        let english = !i18n::is_english();
        let ready = self.status == tr("就绪");
        Language::apply(english, cx);
        if ready {
            self.status = tr("就绪").into();
        }
        if let Some(store) = &self.store
            && let Err(e) = store.set_language(if english { "en" } else { "zh-CN" })
        {
            self.storage_error = Some(tf!("语言未保存 · {e}", "Language not saved · {e}"));
        }
        cx.notify();
    }
}
