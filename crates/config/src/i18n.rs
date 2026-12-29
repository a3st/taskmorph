//! The locale belongs to the editor. Both dictionaries ship inside the executable.
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::LazyLock;
use windows::Win32::Globalization::GetUserDefaultUILanguage;

type Catalog = HashMap<&'static str, &'static str>;

fn catalog(source: &'static str) -> Catalog {
    source
        .lines()
        .filter(|line| !line.is_empty())
        .map(|line| line.split_once('=').expect("expected KEY=value"))
        .collect()
}
static EN: LazyLock<Catalog> = LazyLock::new(|| catalog(include_str!("en-US.lang")));
static RU: LazyLock<Catalog> = LazyLock::new(|| catalog(include_str!("ru-RU.lang")));
thread_local! {
    static RUSSIAN_UI: Cell<bool> = Cell::new(system_russian());
}
fn system_russian() -> bool {
    unsafe { GetUserDefaultUILanguage() & 0x3ff == 0x19 }
}

pub fn select(locale: &str) {
    RUSSIAN_UI.set(match locale {
        "ru-RU" => true,
        "en-US" => false,
        _ => system_russian(),
    });
}

pub fn tr(key: &'static str) -> &'static str {
    let labels = if RUSSIAN_UI.get() { &RU } else { &EN };
    labels
        .get(key)
        .or_else(|| EN.get(key))
        .copied()
        .unwrap_or(key)
}

pub mod keys {
    pub const LAYOUT: &str = "LAYOUT";
    pub const APPEARANCE: &str = "APPEARANCE";
    pub const BEHAVIOR: &str = "BEHAVIOR";
    pub const APPLY: &str = "APPLY";
    pub const DEFAULTS: &str = "DEFAULTS";
    pub const DIRTY: &str = "DIRTY";
    pub const OFFLINE: &str = "OFFLINE";
    pub const SHAPE: &str = "SHAPE";
    pub const COMPACT: &str = "COMPACT";
    pub const COMPACT_HINT: &str = "COMPACT_HINT";
    pub const SPLIT: &str = "SPLIT";
    pub const SPLIT_HINT: &str = "SPLIT_HINT";
    pub const FULL: &str = "FULL";
    pub const FULL_HINT: &str = "FULL_HINT";
    pub const BACKGROUND: &str = "BACKGROUND";
    pub const STYLE_HINT: &str = "STYLE_HINT";
    pub const STYLE: &str = "STYLE";
    pub const AUTO: &str = "AUTO";
    pub const ACRYLIC: &str = "ACRYLIC";
    pub const SOLID: &str = "SOLID";
    pub const NONE: &str = "NONE";
    pub const BG_HINT: &str = "BG_HINT";
    pub const BG_COLOR: &str = "BG_COLOR";
    pub const BORDER: &str = "BORDER";
    pub const BORDER_HINT: &str = "BORDER_HINT";
    pub const BORDER_COLOR: &str = "BORDER_COLOR";
    pub const OPACITY_HINT: &str = "OPACITY_HINT";
    pub const OPACITY: &str = "OPACITY";
    pub const CUSTOM: &str = "CUSTOM";
    pub const OPACITY_VALUE: &str = "OPACITY_VALUE";
    pub const ACCENT: &str = "ACCENT";
    pub const HEX_HINT: &str = "HEX_HINT";
    pub const ALPHA: &str = "ALPHA";
    pub const GENERAL: &str = "GENERAL";
    pub const STARTUP: &str = "STARTUP";
    pub const STARTUP_HINT: &str = "STARTUP_HINT";
    pub const ADMIN: &str = "ADMIN";
    pub const ADMIN_HINT: &str = "ADMIN_HINT";
    pub const CONFIRM: &str = "CONFIRM";
    pub const CONFIRM_HINT: &str = "CONFIRM_HINT";
    pub const RESET: &str = "RESET";
    pub const CANCEL: &str = "CANCEL";
    pub const ON: &str = "ON";
    pub const OFF: &str = "OFF";
    pub const SAVED: &str = "SAVED";
    pub const TIMEOUT: &str = "TIMEOUT";
    pub const APPLIED: &str = "APPLIED";
    pub const REJECTED: &str = "REJECTED";
    pub const INVALID: &str = "INVALID";
    pub const REPAIR: &str = "REPAIR";
    pub const RESET_PENDING: &str = "RESET_PENDING";
    pub const WRITE_ERROR: &str = "WRITE_ERROR";
    pub const START_ERROR: &str = "START_ERROR";
    pub const LANGUAGE: &str = "LANGUAGE";
    pub const SYSTEM_LANG: &str = "SYSTEM_LANG";
    pub const RUSSIAN: &str = "RUSSIAN";
    pub const ENGLISH: &str = "ENGLISH";
    pub const TITLE: &str = "TITLE";
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn both_locales_cover_every_key() {
        for source in [include_str!("ru-RU.lang"), include_str!("en-US.lang")] {
            let entries = catalog(source);
            assert_eq!(
                entries.len(),
                source.lines().filter(|s| !s.is_empty()).count()
            );
            assert_eq!(entries.len(), 58);
            for key in [
                keys::LAYOUT,
                keys::APPEARANCE,
                keys::BEHAVIOR,
                keys::APPLY,
                keys::DEFAULTS,
                keys::DIRTY,
                keys::OFFLINE,
                keys::SHAPE,
                keys::COMPACT,
                keys::COMPACT_HINT,
                keys::SPLIT,
                keys::SPLIT_HINT,
                keys::FULL,
                keys::FULL_HINT,
                keys::BACKGROUND,
                keys::STYLE_HINT,
                keys::STYLE,
                keys::AUTO,
                keys::ACRYLIC,
                keys::SOLID,
                keys::NONE,
                keys::BG_HINT,
                keys::BG_COLOR,
                keys::BORDER,
                keys::BORDER_HINT,
                keys::BORDER_COLOR,
                keys::OPACITY_HINT,
                keys::OPACITY,
                keys::CUSTOM,
                keys::OPACITY_VALUE,
                keys::ACCENT,
                keys::HEX_HINT,
                keys::ALPHA,
                keys::GENERAL,
                keys::STARTUP,
                keys::STARTUP_HINT,
                keys::ADMIN,
                keys::ADMIN_HINT,
                keys::CONFIRM,
                keys::CONFIRM_HINT,
                keys::RESET,
                keys::CANCEL,
                keys::ON,
                keys::OFF,
                keys::SAVED,
                keys::TIMEOUT,
                keys::APPLIED,
                keys::REJECTED,
                keys::INVALID,
                keys::REPAIR,
                keys::RESET_PENDING,
                keys::WRITE_ERROR,
                keys::START_ERROR,
                keys::LANGUAGE,
                keys::SYSTEM_LANG,
                keys::RUSSIAN,
                keys::ENGLISH,
                keys::TITLE,
            ] {
                assert!(!entries[key].trim().is_empty(), "{key}");
                for tag in ["{percent}", "{error}"] {
                    assert_eq!(entries[key].contains(tag), EN[key].contains(tag));
                }
            }
        }
    }
}
