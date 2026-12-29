//! Native TaskMorph shell. Settings are read only at startup and on Apply.
#![windows_subsystem = "windows"]
mod flyouts;
mod language;
mod notifications;
mod paint;
mod pins;
mod placement;
mod popup;
mod preferences;
mod progress;
mod rune;
mod tray;
mod workarea;
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

mod explorer;
mod recovery;

use std::cell::RefCell;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, PCWSTR, Result, w};

const CLASS: PCWSTR = common::SHELL_CLASS;
const REBUILD: u32 = WM_APP + 2;
const EXIT: u32 = WM_APP + 1;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Action {
    Start,
    Tasks,
    Search,
    Window(HWND),
    Tray,
    Microphone,
    Quick,
    Clock,
    Pin(usize),
    Language,
    Widget,
    More,
}

#[derive(Default)]
struct State {
    config: common::config::Config,
    apps: Vec<HWND>,
    pins: Vec<pins::Pin>,
    slots: Vec<Action>,
    page: usize,
    items: preferences::Items,
    dismiss_search: bool,
    press: Option<(HWND, Instant, bool, Action)>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn click(hwnd: HWND, x: i32) {
    let action = STATE.with_borrow(|s| {
        paint::buttons(hwnd, &s.slots, s.page)
            .into_iter()
            .find(|b| b.left <= x && x < b.right)
            .map(|b| b.action)
    });
    if action != Some(Action::Tray) {
        tray::close();
    }
    if action != Some(Action::Language) {
        language::close();
    }
    if matches!(action, Some(Action::Tray | Action::Language)) {
        flyouts::dismiss_native();
    }
    match action {
        Some(Action::Start) => flyouts::shell_action(VK_LWIN),
        Some(Action::Tasks) => explorer::shortcut(VK_TAB),
        Some(Action::Search) => {
            let dismiss = STATE.with_borrow_mut(|s| std::mem::take(&mut s.dismiss_search));
            let active = flyouts::search_active();
            if dismiss || active {
                if active {
                    explorer::escape();
                }
            } else {
                flyouts::shell_action(VK_S);
            }
        }
        Some(Action::Window(window)) => explorer::switch(window),
        Some(Action::Tray) => tray::open(hwnd),
        Some(Action::Microphone) => {
            let _ = std::process::Command::new("explorer.exe").arg("ms-settings:privacy-microphone").spawn();
        }
        Some(Action::Quick) => flyouts::shell_action(VK_A),
        Some(Action::Clock) => flyouts::shell_action(VK_N),
        Some(Action::Pin(i)) => pins::launch(i),
        Some(Action::Widget) => explorer::shortcut(VK_W),
        Some(Action::Language) => {
            let _ = language::open(hwnd);
        }
        Some(Action::More) => STATE.with_borrow_mut(|s| s.page += 1),
        None => {}
    }
    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
}

fn settings() {
    if let Err(e) = std::process::Command::new(common::settings_path()).spawn() {
        unsafe {
            MessageBoxW(
                None,
                &windows::core::HSTRING::from(e.to_string()),
                w!("TaskMorph Config"),
                MB_ICONERROR,
            );
        }
    }
}

fn menu(hwnd: HWND, x: i32) {
    let start = animated_at(hwnd, x) == Some(Action::Start);
    tray::close();
    language::close();
    if start {
        explorer::shortcut(VK_X);
        return;
    }
    unsafe {
        let mut point = POINT::default();
        if GetCursorPos(&mut point).is_err() {
            return;
        }
        let monitor = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut bar = explorer::primary();
        if let Ok(secondary) = FindWindowW(w!("Shell_SecondaryTrayWnd"), None) {
            if MonitorFromWindow(secondary, MONITOR_DEFAULTTONEAREST) == monitor {
                bar = Some(secondary);
            }
        }
        if let Some(bar) = bar {
            let coords = point.x as u16 as usize | ((point.y as u16 as usize) << 16);
            let _ = SetForegroundWindow(hwnd);
            let _ = PostMessageW(Some(bar), WM_CONTEXTMENU, WPARAM(bar.0 as usize), LPARAM(coords as isize));
        }
    }
}

fn refresh_slots() {
    let mut apps = STATE.with_borrow(|s| s.apps.clone());
    explorer::refresh(&mut apps);
    progress::refresh(&apps);
    let slots = STATE.with_borrow(|s| pins::actions(&s.pins, &apps));
    let items = preferences::read();
    STATE.with_borrow_mut(|s| {
        s.items = items;
        s.slots = slots;
        s.apps = apps;
    });
}

fn sync_panels() {
    let hide = STATE.with_borrow(|s| s.config.enabled);
    if hide {
        explorer::hide(STATE.with_borrow(|s| s.config.primary_only))
    } else {
        explorer::restore()
    }
    for hwnd in panels() {
        let visible = hide && !explorer::fullscreen_on(hwnd);
        if !visible {
            workarea::release(hwnd);
            if unsafe { IsWindowVisible(hwnd) }.as_bool() {
                let _ = unsafe { ShowWindow(hwnd, SW_HIDE) };
            }
            continue;
        }
        if panel_look(hwnd).reserve_work_area {
            workarea::reserve(hwnd);
        } else {
            workarea::release(hwnd);
        }
        if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
            let _ = unsafe { ShowWindow(hwnd, SW_SHOWNOACTIVATE) };
        }
        let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        common::APPLY => {
            // Validate before publishing. The message carries no pointers, paths or executable commands.
            let Ok(next) = common::config::load(&common::config::path()) else {
                return LRESULT(0);
            };
            if unsafe { SetTimer(Some(hwnd), 2, 1, None) } == 0 {
                return LRESULT(0);
            }
            STATE.with_borrow_mut(|s| {
                s.config = next;
                s.page = 0;
            });
            return LRESULT(1);
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED => {
            THEME.set(None);
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
        }
        WM_PAINT => paint::draw(hwnd),
        WM_MOUSEMOVE => unsafe {
            let _ = InvalidateRect(Some(hwnd), None, false);
        },
        WM_DESTROY => {
            tray::close();
            paint::forget(hwnd);
            workarea::release(hwnd);
            STATE.with_borrow_mut(|s| {
                if s.press.is_some_and(|p| p.0 == hwnd) {
                    s.press = None;
                }
            })
        }
        WM_LBUTTONDOWN => {
            let Some(action) = animated_at(hwnd, lp.0 as i16 as i32) else {
                return LRESULT(0);
            };
            // The shell can dismiss Search between button-down and button-up.
            let dismiss = action == Action::Search && flyouts::closing_search();
            STATE.with_borrow_mut(|s| {
                s.dismiss_search = dismiss;
                s.press = Some((hwnd, Instant::now(), true, action));
            });
            unsafe {
                SetCapture(hwnd);
            }
            animate(hwnd);
        }
        WM_CAPTURECHANGED => STATE.with_borrow_mut(|s| {
            if let Some((owner, _, true, action)) = s.press
                && owner == hwnd
            {
                s.press = Some((hwnd, Instant::now(), false, action));
            }
        }),
        WM_TIMER if wp.0 == 4 => unsafe {
            // The paint pass requests another frame only while a value is moving.
            let _ = KillTimer(Some(hwnd), 4);
            let _ = InvalidateRect(Some(hwnd), None, false);
        },
        WM_TIMER if wp.0 == 3 => unsafe {
            if !STATE.with_borrow(|s| {
                s.press.is_some_and(|(owner, t, down, _)| {
                    owner == hwnd && t.elapsed().as_millis() < if down { 110 } else { 510 }
                })
            }) {
                let _ = KillTimer(Some(hwnd), 3);
            }
            let _ = InvalidateRect(Some(hwnd), None, false);
        },
        WM_ERASEBKGND => return LRESULT(1),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_LBUTTONUP => {
            let x = lp.0 as i16 as i32;
            let pressed = STATE.with_borrow_mut(|s| {
                if let Some((owner, _, true, action)) = s.press
                    && owner == hwnd
                {
                    s.press = Some((hwnd, Instant::now(), false, action));
                    return Some(action);
                }
                None
            });
            if pressed.is_some() {
                let _ = unsafe { ReleaseCapture() };
                animate(hwnd);
            }
            if (pressed.is_none() && animated_at(hwnd, x).is_none())
                || (pressed.is_some()
                    && animated_at(hwnd, x) == pressed
                    && (0..unsafe { GetDpiForWindow(hwnd) as i32 / 2 })
                        .contains(&(lp.0 as i32 >> 16)))
            {
                click(hwnd, x);
            }
        }
        WM_RBUTTONUP => menu(hwnd, lp.0 as i16 as i32),
        WM_TIMER if wp.0 == 1 => {
            refresh_slots();
            sync_panels();
        }
        WM_DISPLAYCHANGE | WM_DPICHANGED => unsafe {
            let _ = PostMessageW(Some(hwnd), REBUILD, WPARAM(0), LPARAM(0));
        },
        REBUILD => unsafe {
            if SetTimer(Some(hwnd), 2, 300, None) == 0 {
                PostQuitMessage(0)
            }
        },
        WM_CLOSE | EXIT | WM_ENDSESSION if msg != WM_ENDSESSION || wp.0 != 0 => unsafe {
            PostQuitMessage(0)
        },
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

fn panels() -> Vec<HWND> {
    let mut result = Vec::new();
    let mut after = None;
    while let Ok(hwnd) = unsafe { FindWindowExW(None, after, CLASS, None) } {
        result.push(hwnd);
        after = Some(hwnd);
    }
    result
}

thread_local! {
    static THEME: std::cell::Cell<Option<common::dwm::Theme>> = const {std::cell::Cell::new(None)};
}
fn theme() -> common::dwm::Theme {
    if let Some(t) = THEME.get() {
        return t;
    }
    let current = common::dwm::Theme::current();
    THEME.set(Some(current));
    current
}

fn primary(monitor: HMONITOR) -> bool {
    unsafe { MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY) == monitor }
}

fn panel_look(hwnd: HWND) -> common::config::Look {
    let first = primary(unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) });
    STATE.with_borrow(|s| *s.config.look(first))
}

unsafe extern "system" fn screen(monitor: HMONITOR, _: HDC, area: *mut RECT, data: LPARAM) -> BOOL {
    let mut x = 96;
    let mut y = 96;
    unsafe {
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y);
        let screens = &mut *(data.0 as *mut Vec<(RECT, i32, bool)>);
        screens.push((*area, (48 * y as i32 + 48) / 96, primary(monitor)));
    }
    TRUE
}

fn animated_at(hwnd: HWND, x: i32) -> Option<Action> {
    STATE.with_borrow(|s| {
        paint::buttons(hwnd, &s.slots, s.page)
            .iter()
            .find(|b| {
                matches!(b.action, Action::Start | Action::Search | Action::Tasks)
                    && (b.left..b.right).contains(&x)
            })
            .map(|b| b.action)
    })
}

fn animate(hwnd: HWND) {
    unsafe {
        let _ = SetTimer(Some(hwnd), 3, 15, None);
        let _ = InvalidateRect(Some(hwnd), None, false);
    }
}

fn create_panels() -> Result<()> {
    let mut screens: Vec<(RECT, i32, bool)> = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            None,
            None,
            Some(screen),
            LPARAM((&raw mut screens) as isize),
        )
        .ok()?;
        let settings = STATE.with_borrow(|s| s.config);
        for (r, height, primary) in screens {
            if !primary && settings.primary_only {
                continue;
            }
            let look = settings.look(primary);
            let edge = (look.margin_edge * height as f32 / 48.).round() as i32;
            let shift = height / 4 - edge.min((r.bottom - r.top - height).max(0));
            {
                let hwnd = CreateWindowExW(
                    WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    CLASS,
                    w!("TaskMorph Shell"),
                    WS_POPUP,
                    r.left,
                    r.bottom - height - height / 2 + shift,
                    r.right - r.left,
                    height + height / 2,
                    None,
                    None,
                    Some(GetModuleHandleW(None)?.into()),
                    None,
                )?;
                paint::draw(hwnd);
                language::install_tip(hwnd, height);
                if settings.enabled {
                    let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                }
            }
        }
        let first = panels()
            .into_iter()
            .next()
            .ok_or_else(windows::core::Error::from_thread)?;
        if SetTimer(Some(first), 1, 500, None) == 0 {
            return Err(windows::core::Error::from_thread());
        }
    }
    Ok(())
}

fn notification_host(host: &mut Option<notifications::Host>) -> Result<()> {
    let enabled = STATE.with_borrow(|s| s.config.enabled);
    if enabled && host.is_none() {
        *host = Some(notifications::start()?);
    } else if !enabled && host.take().is_some() {
        notifications::announce();
    }
    Ok(())
}

fn run() -> Result<()> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let path = common::config::path();
        let settings = if path.exists() {
            common::config::load(&path).unwrap_or_else(|e| {
                MessageBoxW(
                    None,
                    &windows::core::HSTRING::from(e),
                    w!("TaskMorph — config.json"),
                    MB_ICONWARNING,
                );
                common::config::Config {
                    enabled: false,
                    ..Default::default()
                }
            })
        } else {
            common::config::Config::default()
        };
        STATE.with_borrow_mut(|s| s.config = settings);
        let pins = pins::load();
        STATE.with_borrow_mut(|s| s.pins = pins);
        let class = WNDCLASSW {
            hInstance: GetModuleHandleW(None)?.into(),
            lpszClassName: CLASS,
            lpfnWndProc: Some(procedure),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(windows::core::Error::from_thread());
        }
        language::init()?;
        tray::init()?;
        refresh_slots();
        create_panels()?;
        let _events = placement::watch();
        if !explorer::start_guard() {
            return Err(windows::core::Error::from_thread());
        }
        let mut host = None;
        notification_host(&mut host)?;
        sync_panels();
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            if msg.message == WM_TIMER && msg.wParam.0 == 2 {
                tray::close();
                language::close();
                for hwnd in panels() {
                    workarea::release(hwnd);
                    let _ = DestroyWindow(hwnd);
                }
                create_panels()?;
                notification_host(&mut host)?;
                sync_panels();
                continue;
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        for hwnd in panels() {
            workarea::release(hwnd);
        }
    }
    Ok(())
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args == ["--settings"] {
        settings();
        return;
    }
    if args == ["--exit"] || args == ["--restore"] {
        for hwnd in panels() {
            let _ = unsafe { PostMessageW(Some(hwnd), EXIT, WPARAM(0), LPARAM(0)) };
        }
        explorer::restore();
        return;
    }
    if !unsafe { windows::Win32::UI::Shell::IsUserAnAdmin() }.as_bool()
        && common::config::load(&common::config::path()).is_ok_and(|cfg| cfg.run_admin)
    {
        unsafe {
            let path = windows::core::HSTRING::from(common::shell_path().as_os_str());
            let result = windows::Win32::UI::Shell::ShellExecuteW(
                None,
                w!("runas"),
                &path,
                None,
                None,
                SW_SHOWNORMAL,
            );
            if result.0 as usize <= 32 {
                MessageBoxW(
                    None,
                    w!("Не удалось запустить оболочку с правами администратора."),
                    w!("TaskMorph"),
                    MB_ICONWARNING,
                );
            }
        }
        return;
    }
    let Ok(_mutex) = (unsafe { CreateMutexW(None, false, w!("Local\\TaskMorph.SingleInstance")) })
    else {
        return;
    };
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        settings();
        return;
    }
    explorer::restore();
    let result = run();
    for hwnd in panels() {
        let _ = unsafe { DestroyWindow(hwnd) };
    }
    explorer::restore();
    if let Err(e) = result {
        unsafe {
            MessageBoxW(
                None,
                &windows::core::HSTRING::from(e.to_string()),
                w!("TaskMorph Shell"),
                MB_ICONERROR,
            )
        };
    }
}
