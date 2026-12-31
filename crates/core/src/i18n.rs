//! A single language for the desktop process and its worker threads.
//! Do not translate server data, user input, identifiers or command arguments.
use std::{
    collections::HashMap,
    sync::{
        LazyLock,
        atomic::{AtomicBool, Ordering},
    },
};
#[path = "english.rs"]
mod english;
static ENGLISH: AtomicBool = AtomicBool::new(false);
static EN: LazyLock<HashMap<&str, &str>> =
    LazyLock::new(|| english::TEXT.iter().copied().collect());

pub fn set_english(enabled: bool) {
    ENGLISH.store(enabled, Ordering::Relaxed);
}
pub fn is_english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}
pub fn tr(source: &'static str) -> &'static str {
    if is_english() {
        EN.get(source).copied().unwrap_or(source)
    } else {
        source
    }
}
/// Both templates are type-checked, including implicit format arguments.
#[macro_export]
macro_rules! tf {
    ($zh:literal, $en:literal $(, $($args:tt)*)?) => {{
        if $crate::i18n::is_english() {
            format!($en $(, $($args)*)?)
        } else {
            format!($zh $(, $($args)*)?)
        }
    }};
}

/// Refresh a placeholder owned by RD. Never call this on editable content.
pub fn placeholder(current: &str) -> Option<&'static str> {
    if is_english() {
        EN.get(current).copied()
    } else {
        english::TEXT
            .iter()
            .find_map(|&(zh, en)| (current == en).then_some(zh))
    }
}

#[test]
fn dictionary_has_unique_keys_and_nonempty_translations() {
    assert_eq!(EN.len(), english::TEXT.len());
    for (zh, en) in english::TEXT {
        assert!(!zh.trim().is_empty() && !en.trim().is_empty(), "{zh}");
    }
}
