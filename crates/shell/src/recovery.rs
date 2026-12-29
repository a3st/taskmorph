use windows::Win32::Foundation::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

pub const HIDDEN: PCWSTR = w!("TaskMorph.Panel.Hidden");
pub const READY: PCWSTR = w!("Local\\TaskMorph.Panel.Ready");

pub fn taskbars(mut visit: impl FnMut(HWND)) {
    for class in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")] {
        let mut after = None;
        while let Ok(hwnd) = unsafe { FindWindowExW(None, after, class, None) } {
            after = Some(hwnd);
            if unsafe { !GetPropW(hwnd, HIDDEN).0.is_null() || FindWindowExW(Some(hwnd), None, common::HOST_CLASS, None).is_ok() } {
                visit(hwnd);
            }
        }
    }
}

pub fn restore() {
    taskbars(|hwnd| unsafe {
        if !GetPropW(hwnd, HIDDEN).0.is_null() && ShowWindowAsync(hwnd, SW_SHOWNOACTIVATE).as_bool() {
            let _ = RemovePropW(hwnd, HIDDEN);
        }
    });
}

