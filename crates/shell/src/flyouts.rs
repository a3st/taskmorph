use super::*;

use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::core::PWSTR;

pub fn program(window: HWND) -> Option<String> {
    unsafe {
        let mut pid = 0;
        GetWindowThreadProcessId(window, Some(&mut pid));
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return None;
        };
        let mut path = [0u16; 512];
        let mut len = path.len() as u32;
        let result = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut len,
        );
        let _ = CloseHandle(handle);
        result.ok()?;
        Some(String::from_utf16_lossy(&path[..len as usize]).to_ascii_lowercase())
    }
}

fn is_search(win: HWND) -> bool {
    !win.is_invalid()
        && program(win)
            .is_some_and(|p| p.ends_with(r"\searchhost.exe") || p.ends_with(r"\searchapp.exe"))
}

// Remember only the Search transition, not the identity of other apps.
// On some Windows builds activation changes before WM_LBUTTONDOWN arrives.
thread_local! {
    static SEARCH: std::cell::Cell<(bool, Option<Instant>)> = const {std::cell::Cell::new((false,None))};
}

pub fn foreground(window: HWND) {
    let now = is_search(window);
    let (was, closed) = SEARCH.get();
    SEARCH.set((
        now,
        if now {
            None
        } else if was {
            Some(Instant::now())
        } else {
            closed
        },
    ));
}

pub fn search_active() -> bool {
    is_search(unsafe { GetForegroundWindow() })
}

pub fn closing_search() -> bool {
    let (was, closed) = SEARCH.replace((false, None));
    if search_active() {
        return true;
    }
    let recently_closed = closed.is_some_and(|at| at.elapsed() < Duration::from_millis(160));
    recently_closed
        || (was && closed.is_none() && unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } < 0)
}
pub fn shell_action(key: VIRTUAL_KEY) {
    explorer::shortcut(key);
}

fn native_popup(hwnd: HWND) -> bool {
    program(hwnd).is_some_and(|path| {
        matches!(
            path.rsplit('\\').next(),
            Some(
                "startmenuexperiencehost.exe"
                    | "searchhost.exe"
                    | "searchapp.exe"
                    | "shellexperiencehost.exe"
                    | "shellhost.exe"
                    | "shellexperiencehostbroker.exe"
            )
        )
    })
}

pub fn dismiss_native() {
    if native_popup(unsafe { GetForegroundWindow() }) {
        explorer::escape();
    }
}

pub fn close_custom(front: HWND) {
    if native_popup(front) {
        tray::close();
        language::close();
    }
}
