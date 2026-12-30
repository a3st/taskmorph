//! Native TaskMorph shell. Settings are read only at startup and on Apply.
#![windows_subsystem = "windows"]
mod appmenu;
mod flyouts;
mod i18n;
mod jumps;
use crate::i18n::{keys as k, tr};
mod language;
mod menu_style;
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
    order: Vec<Action>,
    drag: Option<Drag>,
    page: usize,
    items: preferences::Items,
    dismiss_search: bool,
    press: Option<(HWND, Instant, bool, Action)>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::default();
}

fn button_at(buttons: &[paint::Button], x: i32) -> Option<Action> {
    buttons
        .iter()
        .find(|b| (b.left..b.right).contains(&x))
        .map(|b| b.action)
}

#[test]
fn right_click_targets_the_visible_window_at_the_button_edge() {
    let first = Action::Window(HWND(1 as _));
    let second = Action::Window(HWND(2 as _));
    let buttons = [
        paint::Button {
            left: 10,
            right: 50,
            action: first,
        },
        paint::Button {
            left: 50,
            right: 75,
            action: second,
        },
    ];
    assert_eq!(button_at(&buttons, 49), Some(first));
    assert_eq!(button_at(&buttons, 50), Some(second));
    assert_eq!(button_at(&buttons, 75), None);
}

fn action_at(hwnd: HWND, x: i32) -> Option<Action> {
    STATE.with_borrow(|s| button_at(&paint::buttons(hwnd, &s.slots, s.page), x))
}

fn click(hwnd: HWND, x: i32) {
    let action = action_at(hwnd, x);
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
            let _ = std::process::Command::new("explorer.exe")
                .arg("ms-settings:privacy-microphone")
                .spawn();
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
                i18n::wide(k::CONFIG_TITLE),
                MB_ICONERROR,
            );
        }
    }
}

fn menu(hwnd: HWND, x: i32) {
    let action = action_at(hwnd, x);
    tray::close();
    language::close();
    if action == Some(Action::Start) {
        explorer::shortcut(VK_X);
        return;
    }
    unsafe {
        let mut point = POINT::default();
        if GetCursorPos(&mut point).is_err() {
            return;
        }
        if let Some(app @ (Action::Window(_) | Action::Pin(_))) = action {
            appmenu::show(hwnd, app, point);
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
            let _ = PostMessageW(
                Some(bar),
                WM_CONTEXTMENU,
                WPARAM(bar.0 as usize),
                LPARAM(coords as isize),
            );
        }
    }
}

#[derive(Clone, Copy)]
struct Drag {
    owner: HWND,
    start: i32,
    source: Action,
    active: bool,
}

fn crossed(buttons: &[paint::Button], source: Action, x: i32) -> Option<Action> {
    let center = |b: &paint::Button| (b.left + b.right) / 2;
    let origin = center(buttons.iter().find(|b| b.action == source)?);
    buttons
        .iter()
        .filter(|b| matches!(b.action, Action::Pin(_) | Action::Window(_)))
        .filter(|b| {
            let mid = center(b);
            (origin < mid && mid <= x) || (x <= mid && mid < origin)
        })
        .min_by_key(|b| (center(b) - x).abs())
        .map(|b| b.action)
}

#[test]
fn neighbor_moves_once_at_its_center() {
    use Action::Pin;
    let buttons: Vec<_> = (0..3)
        .map(|i| paint::Button {
            left: i * 40,
            right: i * 40 + 40,
            action: Pin(i as usize),
        })
        .collect();
    assert_eq!(crossed(&buttons, Pin(1), 21), None);
    assert_eq!(crossed(&buttons, Pin(1), 20), Some(Pin(0)));
    assert_eq!(crossed(&buttons, Pin(0), 21), None);
    assert_eq!(crossed(&buttons, Pin(0), 110), Some(Pin(2)));
}

fn move_drag(hwnd: HWND, x: i32) {
    let threshold = unsafe { GetSystemMetrics(SM_CXDRAG) }.max(1);
    let Some(source) = STATE.with_borrow_mut(|s| {
        let drag = s.drag.as_mut()?;
        if drag.owner != hwnd {
            return None;
        }
        drag.active |= (x - drag.start).abs() >= threshold;
        drag.active.then_some(drag.source)
    }) else {
        return;
    };
    let buttons = STATE.with_borrow(|s| paint::buttons(hwnd, &s.slots, s.page));
    let Some(target) = crossed(&buttons, source, x) else {
        return;
    };
    STATE.with_borrow_mut(|s| {
        if let Some(to) = s.slots.iter().position(|a| *a == target)
            && let Some(from) = s.slots.iter().position(|a| *a == source)
            && reorder(&mut s.slots, source, target)
        {
            let key = s.order.remove(from);
            s.order.insert(to, key);
        }
    });
    for panel in panels() {
        let _ = unsafe { InvalidateRect(Some(panel), None, false) };
    }
}

fn reorder(order: &mut Vec<Action>, source: Action, target: Action) -> bool {
    let Some(from) = order.iter().position(|a| *a == source) else {
        return false;
    };
    let Some(to) = order.iter().position(|a| *a == target) else {
        return false;
    };
    if from == to {
        return false;
    }
    order.remove(from);
    order.insert(to, source);
    true
}

#[test]
fn drag_moves_both_ways_and_ignores_system_buttons() {
    use Action::*;
    let window = Window(HWND(1 as _));
    let mut order = vec![Pin(0), Pin(1), window];
    assert!(reorder(&mut order, window, Pin(0)));
    assert_eq!(order, [window, Pin(0), Pin(1)]);
    assert!(!reorder(&mut order, window, Start));
    assert!(reorder(&mut order, window, Pin(1)));
    assert_eq!(order, [Pin(0), Pin(1), window]);
}

impl State {
    fn arrange(&mut self, slots: Vec<Action>) {
        // A running pinned application occupies its shortcut's logical slot.
        let keys: Vec<_> = slots
            .iter()
            .enumerate()
            .map(|(i, &action)| {
                if i < self.pins.len() {
                    Action::Pin(i)
                } else {
                    action
                }
            })
            .collect();
        self.order.retain(|key| keys.contains(key));
        for &key in &keys {
            if !self.order.contains(&key) {
                self.order.push(key);
            }
        }
        self.slots = self
            .order
            .iter()
            .filter_map(|key| keys.iter().position(|k| k == key).map(|i| slots[i]))
            .collect();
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
        s.arrange(slots);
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
    if matches!(
        msg,
        WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR
    ) && let Some(result) = appmenu::forward(hwnd, msg, wp, lp)
    {
        return result;
    }
    match msg {
        common::APPLY => {
            // Validate before publishing. The message carries no pointers, paths or executable commands.
            let Ok(next) = common::config::load(&common::config::path()) else {
                return LRESULT(0);
            };
            if unsafe { SetTimer(Some(hwnd), 2, 1, None) } == 0 {
                return LRESULT(0);
            }
            i18n::select(next.language);
            STATE.with_borrow_mut(|s| {
                s.config = next;
                s.page = 0;
            });
            return LRESULT(1);
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED => {
            if msg == WM_SETTINGCHANGE {
                i18n::select(STATE.with_borrow(|s| s.config.language));
            }
            THEME.set(None);
            let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
        }
        WM_PAINT => paint::draw(hwnd),
        WM_MOUSEMOVE => unsafe {
            if STATE.with_borrow(|s| s.drag.is_some()) {
                move_drag(hwnd, lp.0 as i16 as i32);
            }
            let _ = InvalidateRect(Some(hwnd), None, false);
        },
        WM_DESTROY => {
            tray::close();
            paint::forget(hwnd);
            workarea::release(hwnd);
            STATE.with_borrow_mut(|s| {
                if s.drag.is_some_and(|d| d.owner == hwnd) {
                    s.drag = None;
                }
                if s.press.is_some_and(|p| p.0 == hwnd) {
                    s.press = None;
                }
            })
        }
        WM_LBUTTONDOWN => {
            let x = lp.0 as i16 as i32;
            if let Some(action @ (Action::Window(_) | Action::Pin(_))) = action_at(hwnd, x) {
                STATE.with_borrow_mut(|s| {
                    s.drag = Some(Drag {
                        owner: hwnd,
                        start: x,
                        source: action,
                        active: false,
                    })
                });
                unsafe {
                    SetCapture(hwnd);
                }
                return LRESULT(0);
            }
            let Some(action) = animated_at(hwnd, x) else {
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
            if s.drag.is_some_and(|d| d.owner == hwnd) {
                s.drag = None;
            }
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
            if STATE.with_borrow(|s| s.drag.is_some()) {
                move_drag(hwnd, x);
                let drag = STATE.with_borrow_mut(|s| s.drag.take());
                let _ = unsafe { ReleaseCapture() };
                let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
                if let Some(drag) = drag
                    && (drag.active
                        || drag.owner != hwnd
                        || action_at(hwnd, x) != Some(drag.source))
                {
                    return LRESULT(0);
                }
            }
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
            pins::refresh();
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
    action_at(hwnd, x).filter(|a| matches!(a, Action::Start | Action::Search | Action::Tasks))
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

fn run(settings: common::config::Config) -> Result<()> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        STATE.with_borrow_mut(|s| s.config = settings);
        pins::refresh();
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
    let path = common::config::path();
    let loaded = if path.exists() {
        common::config::load(&path)
    } else {
        Ok(common::config::Config::default())
    };
    if let Ok(cfg) = &loaded {
        i18n::select(cfg.language);
    }
    if let Ok(cfg) = &loaded
        && cfg.run_admin
        && !unsafe { windows::Win32::UI::Shell::IsUserAnAdmin() }.as_bool()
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
                    i18n::wide(k::ELEVATION_FAILED),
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
    let settings = loaded.unwrap_or_else(|error| {
        unsafe {
            MessageBoxW(
                None,
                &windows::core::HSTRING::from(error),
                w!("TaskMorph — config.json"),
                MB_ICONWARNING,
            );
        }
        common::config::Config {
            enabled: false,
            ..Default::default()
        }
    });
    let result = run(settings);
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
