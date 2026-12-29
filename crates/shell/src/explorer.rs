//! Only hide Explorer windows that we can identify and mark for recovery.
use super::*;
use std::os::windows::process::CommandExt;
use windows::Win32::System::Threading::*;

pub use crate::recovery::restore;
use crate::recovery::{HIDDEN, READY, taskbars};

pub fn hide(primary_only: bool) {
    taskbars(|hwnd| unsafe {
        if primary_only && !super::primary(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)) {
            if !GetPropW(hwnd, HIDDEN).0.is_null()
                && ShowWindowAsync(hwnd, SW_SHOWNOACTIVATE).as_bool()
            {
                let _ = RemovePropW(hwnd, HIDDEN);
            }
            return;
        }
        if IsWindowVisible(hwnd).as_bool()
            && SetPropW(hwnd, HIDDEN, Some(HANDLE(std::ptr::dangling_mut()))).is_ok()
        {
            if !ShowWindowAsync(hwnd, SW_HIDE).as_bool() {
                let _ = RemovePropW(hwnd, HIDDEN);
            }
        }
    });
}

pub fn primary() -> Option<HWND> {
    unsafe {
        let desktop = GetShellWindow();
        let mut process = 0;
        GetWindowThreadProcessId(desktop, Some(&mut process));
        let mut after = None;
        while let Ok(hwnd) = FindWindowExW(None, after, w!("Shell_TrayWnd"), None) {
            after = Some(hwnd);
            let mut owner = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut owner));
            if (process != 0 && owner == process)
                || FindWindowExW(Some(hwnd), None, common::HOST_CLASS, None).is_ok()
            {
                return Some(hwnd);
            }
        }
        None
    }
}

// Never hide the shell until the guard has a handle to this process.
pub fn start_guard() -> bool {
    unsafe {
        let Ok(event) = CreateEventW(None, true, false, READY) else {
            return false;
        };
        let started = std::env::current_exe().and_then(|exe| {
            std::process::Command::new(exe.with_file_name("taskmorph-guard.exe"))
                .arg(std::process::id().to_string())
                .creation_flags(CREATE_NO_WINDOW.0)
                .spawn()
        });
        let ready = started.is_ok() && WaitForSingleObject(event, 5000) == WAIT_OBJECT_0;
        let _ = CloseHandle(event);
        ready
    }
}

pub fn escape() {
    send_key(VK_ESCAPE, false)
}
pub fn shortcut(key: VIRTUAL_KEY) {
    send_key(key, key != VK_LWIN)
}
fn send_key(key: VIRTUAL_KEY, with_win: bool) {
    let input = |vk, flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let keys = [
        input(VK_LWIN, KEYBD_EVENT_FLAGS(0)),
        input(key, KEYBD_EVENT_FLAGS(0)),
        input(key, KEYEVENTF_KEYUP),
        input(VK_LWIN, KEYEVENTF_KEYUP),
    ];
    let sequence = if !with_win { &keys[1..3] } else { &keys[..] };
    unsafe { SendInput(sequence, size_of::<INPUT>() as i32) };
}

pub fn fullscreen_on(panel: HWND) -> bool {
    unsafe {
        let front = GetForegroundWindow();
        if front.is_invalid() || front == GetShellWindow() || IsIconic(front).as_bool() {
            return false;
        }
        let mut class = [0u16; 64];
        let n = GetClassNameW(front, &mut class);
        if matches!(
            String::from_utf16_lossy(&class[..n as usize]).as_str(),
            "Progman"
                | "WorkerW"
                | "Windows.UI.Core.CoreWindow"
                | "Shell_TrayWnd"
                | "Shell_SecondaryTrayWnd"
        ) {
            return false;
        }
        let screen = MonitorFromWindow(panel, MONITOR_DEFAULTTONULL);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut bounds = RECT::default();
        GetMonitorInfoW(screen, &mut info).as_bool()
            && GetWindowRect(front, &mut bounds).is_ok()
            && bounds == info.rcMonitor
    }
}

// Ask the application to handle the same system command as its title bar.
// Elevated dialogs such as Rufus can reject ShowWindowAsync from the panel.
fn system_command(hwnd: HWND, command: u32, fallback: SHOW_WINDOW_CMD) {
    unsafe {
        if PostMessageW(
            Some(hwnd),
            WM_SYSCOMMAND,
            WPARAM(command as usize),
            LPARAM(0),
        )
        .is_err()
        {
            let _ = ShowWindowAsync(hwnd, fallback);
        }
    }
}

pub fn window_menu(
    panel: HWND,
    window: HWND,
    point: POINT,
    menu: HMENU,
    icon: Option<HICON>,
    extended: bool,
    pinned: bool,
) -> u32 {
    unsafe {
        if !window.is_invalid()
            && IsWindow(Some(window)).as_bool()
            && IsWindowEnabled(window).as_bool()
        {
            let style = WINDOW_STYLE(GetWindowLongW(window, GWL_STYLE) as u32);
            let minimized = IsIconic(window).as_bool();
            let maximized = IsZoomed(window).as_bool();

            let system = GetSystemMenu(window, false);
            let controls = if extended {
                CreatePopupMenu().ok().filter(|sub| {
                    let name = i18n::wide(k::WINDOW_CONTROLS);
                    if AppendMenuW(menu, MF_POPUP, sub.0 as usize, name).is_err() {
                        let _ = DestroyMenu(*sub);
                        return false;
                    }
                    true
                })
            } else {
                None
            };
            // The target window supplies command availability, TaskMorph supplies the labels.
            for (command, enabled, key) in [
                (SC_RESTORE, minimized || maximized, k::RESTORE),
                (
                    SC_MINIMIZE,
                    !minimized && style.contains(WS_MINIMIZEBOX),
                    k::MINIMIZE,
                ),
                (
                    SC_MAXIMIZE,
                    !maximized && style.contains(WS_MAXIMIZEBOX),
                    k::MAXIMIZE,
                ),
                (SC_CLOSE, true, k::CLOSE_WINDOW),
            ] {
                if command != SC_CLOSE && !extended {
                    continue;
                }
                let state = GetMenuState(system, command, MF_BYCOMMAND);
                let close_disabled = command == SC_CLOSE
                    && state != u32::MAX
                    && state & (MF_DISABLED | MF_GRAYED).0 != 0;
                let flags = if enabled && !close_disabled {
                    MF_STRING
                } else {
                    MF_GRAYED
                };
                let _ = AppendMenuW(
                    if command == SC_CLOSE {
                        menu
                    } else {
                        controls.unwrap_or(menu)
                    },
                    flags,
                    command as usize,
                    i18n::wide(key),
                );
            }
        }
        let _ = SetForegroundWindow(panel);
        let command = if extended {
            None
        } else {
            menu_style::track(panel, menu, point, icon, pinned)
        }
        .unwrap_or_else(|| {
            TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN | TPM_CENTERALIGN,
                point.x,
                point.y,
                None,
                panel,
                None,
            )
            .0 as u32
        });

        let _ = PostMessageW(Some(panel), WM_NULL, WPARAM(0), LPARAM(0));
        if command < SC_SIZE || window.is_invalid() || !IsWindow(Some(window)).as_bool() {
            return command;
        }
        let _ = SetForegroundWindow(window);
        match command {
            SC_RESTORE => system_command(window, command, SW_RESTORE),
            SC_MINIMIZE => system_command(window, command, SW_MINIMIZE),
            SC_MAXIMIZE => system_command(window, command, SW_MAXIMIZE),
            SC_CLOSE => {
                let _ = PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            _ => {}
        }
        command
    }
}

pub fn switch(hwnd: HWND) {
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return;
        }
        // A modal dialog disables the taskbar owner. Activate its visible popup.
        let popup = GetLastActivePopup(hwnd);
        let target = if IsWindowVisible(popup).as_bool() && IsWindowEnabled(popup).as_bool() {
            popup
        } else {
            hwnd
        };
        if IsIconic(hwnd).as_bool() {
            system_command(hwnd, SC_RESTORE, SW_RESTORE);
        } else if GetForegroundWindow() == hwnd && target == hwnd {
            system_command(hwnd, SC_MINIMIZE, SW_MINIMIZE);
            return;
        }
        if target != hwnd && IsIconic(target).as_bool() {
            system_command(target, SC_RESTORE, SW_RESTORE);
        }
        let _ = SetForegroundWindow(target);
    }
}

unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
    unsafe {
        let style = WINDOW_EX_STYLE(GetWindowLongW(hwnd, GWL_EXSTYLE) as u32);
        if !IsWindowVisible(hwnd).as_bool()
            || style.0 & (WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE).0 != 0
            || !style.contains(WS_EX_APPWINDOW) && GetWindow(hwnd, GW_OWNER).is_ok()
            || GetWindowTextLengthW(hwnd) == 0
            || hwnd == GetShellWindow()
        {
            return TRUE;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(hwnd, DWMWA_CLOAKED, (&raw mut cloaked).cast(), 4);
        if cloaked == 0 {
            let list = &mut *(data.0 as *mut Vec<HWND>);
            list.push(hwnd);
        }
        TRUE
    }
}

pub fn refresh(list: &mut Vec<HWND>) {
    let mut found: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(collect), LPARAM((&raw mut found) as isize)) };
    list.retain(|w| found.contains(w));
    for hwnd in found {
        if !list.contains(&hwnd) {
            list.push(hwnd);
        }
    }
}

pub fn icon(hwnd: HWND) -> HICON {
    unsafe {
        let mut value = 0;
        let _ = SendMessageTimeoutW(
            hwnd,
            WM_GETICON,
            WPARAM(ICON_BIG as usize),
            LPARAM(GetDpiForWindow(hwnd) as isize),
            SMTO_ABORTIFHUNG,
            20,
            Some(&mut value),
        );
        if value == 0 {
            value = GetClassLongPtrW(hwnd, GCLP_HICON)
        }
        if value == 0 {
            value = GetClassLongPtrW(hwnd, GCLP_HICONSM)
        }
        if value == 0 {
            return LoadIconW(None, IDI_APPLICATION).unwrap_or_default();
        }
        HICON(value as _)
    }
}
