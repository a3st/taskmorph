pub use common::i18n::select;

common::translations! {
    RECENT,
    TASKS,
    FILE_EXPLORER,
    PROGRAM,
    WINDOWS_MENU,
    PIN,
    UNPIN,
    WINDOW_CONTROLS,
    RESTORE,
    MINIMIZE,
    MAXIMIZE,
    CLOSE_WINDOW,
    NO_ICONS,
    KEYBOARD,
    SPACE,
    KEYBOARD_TIP,
    KEYBOARD_SETTINGS,
    US_LAYOUT,
    RUSSIAN_LAYOUT,
    ELEVATION_FAILED,
    CONFIG_TITLE,
}

pub fn wide(key: &'static str) -> &'static windows::core::HSTRING {
    MESSAGES.wide(key)
}

// Explorer can use a different locale from the one selected in TaskMorph.
pub fn is_pin_label(text: &str, pinned: bool) -> bool {
    MESSAGES.matches(if pinned { keys::UNPIN } else { keys::PIN }, text)
}

#[test]
fn pin_label_follows_the_setting_while_explorer_can_use_either_language() {
    select("ru-RU");
    let tip = wide(keys::KEYBOARD_TIP);
    assert_eq!(tip, &windows::core::HSTRING::from(tr(keys::KEYBOARD_TIP)));
    assert_eq!(tr(keys::PIN), "Закрепить на панели задач");
    assert!(is_pin_label("unpin from taskbar", true));
    select("en-US");
    assert_ne!(tip, &windows::core::HSTRING::from(tr(keys::KEYBOARD_TIP)));
    assert_eq!(tr(keys::PIN), "Pin to taskbar");
    assert_eq!(tr(keys::UNPIN), "Unpin from taskbar");
    assert!(is_pin_label("закрепить на панели задач", false));
    select("system");
}
