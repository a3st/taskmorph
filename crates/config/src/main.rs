#![windows_subsystem = "windows"]
//! The only process that owns the editable draft, persistence and Windows startup.
mod i18n;
use crate::i18n::{keys as k, tr};
mod settings;
mod startup;
mod storage;
use common::{config, dwm};
use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::HSTRING;

fn main() {
    settings::run();
}

fn show_error(text: &str) {
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            &HSTRING::from(tr(k::TITLE)),
            MB_ICONERROR,
        );
    }
}

// One shell process owns all monitors. Notify one panel and wait for its
// acknowledgement, but don't block the editor indefinitely on a hung shell.
fn apply_to_shell() -> &'static str {
    unsafe {
        let Ok(hwnd) = FindWindowW(common::SHELL_CLASS, None) else {
            return tr(k::SAVED);
        };
        let mut reply = 0;
        if SendMessageTimeoutW(
            hwnd,
            common::APPLY,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            2500,
            Some(&mut reply),
        )
        .0 == 0
        {
            return tr(k::TIMEOUT);
        }
        if reply == 1 {
            tr(k::APPLIED)
        } else {
            tr(k::REJECTED)
        }
    }
}
