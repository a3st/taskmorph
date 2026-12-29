//! Shared UI language selection. Each executable embeds only its own labels.
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::OnceLock;
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows_core::HSTRING;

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

struct Label {
    text: &'static str,
    wide: OnceLock<HSTRING>,
}

type Catalog = HashMap<&'static str, Label>;

fn parse(data: &'static str) -> Catalog {
    data.lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let (key, text) = line.split_once('=').expect("expected KEY=value");
            (
                key,
                Label {
                    text,
                    wide: OnceLock::new(),
                },
            )
        })
        .collect()
}

pub struct Messages {
    en: Catalog,
    ru: Catalog,
}

impl Messages {
    pub fn new(en: &'static str, ru: &'static str) -> Self {
        Self {
            en: parse(en),
            ru: parse(ru),
        }
    }

    fn lookup(&self, key: &str) -> Option<&Label> {
        if RUSSIAN_UI.get()
            && let Some(label) = self.ru.get(key)
        {
            return Some(label);
        }
        self.en.get(key)
    }

    pub fn text(&self, key: &'static str) -> &'static str {
        self.lookup(key).map_or(key, |entry| entry.text)
    }

    // Some native controls keep a pointer beyond the original SendMessage call.
    pub fn wide(&'static self, key: &'static str) -> &'static HSTRING {
        let label = self.lookup(key).expect("missing embedded translation");
        label.wide.get_or_init(|| HSTRING::from(label.text))
    }

    pub fn matches(&self, key: &str, lowercase: &str) -> bool {
        [&self.en, &self.ru].into_iter().any(|dict| {
            dict.get(key)
                .is_some_and(|entry| entry.text.to_lowercase() == lowercase)
        })
    }

    #[doc(hidden)]
    pub fn check(&self, keys: &[&str], sources: [&str; 2]) {
        for (entries, source) in [(&self.en, sources[0]), (&self.ru, sources[1])] {
            assert_eq!(
                entries.len(),
                source.lines().filter(|s| !s.is_empty()).count(),
                "duplicate key"
            );
            assert_eq!(entries.len(), keys.len());
            for &key in keys {
                let text = entries[key].text;
                assert!(!text.trim().is_empty(), "{key}");
                for tag in ["{percent}", "{error}"] {
                    assert_eq!(text.contains(tag), self.en[key].text.contains(tag), "{key}");
                }
            }
        }
    }
}

/// Declare translation keys once, together with a test for both dictionaries.
#[macro_export]
macro_rules! translations {
    ($($key:ident),+ $(,)?) => {
        pub mod keys {
            $(pub const $key:&str=stringify!($key);)+
        }
        const EN:&str=include_str!("en-US.lang");
        const RU:&str=include_str!("ru-RU.lang");
        static MESSAGES:std::sync::LazyLock<$crate::i18n::Messages>=
            std::sync::LazyLock::new(||$crate::i18n::Messages::new(EN,RU));
        pub fn tr(key:&'static str)->&'static str{MESSAGES.text(key)}
        #[test]
        fn both_languages_cover_every_key() {
            MESSAGES.check(&[$(keys::$key),+],[EN,RU]);
        }
    };
}
