use crate::i18n::{keys as k, tr};
mod canvas;
mod pages;
mod ui;

use crate::{config, dwm, startup, storage};
use canvas::Canvas;
use config::Config;
use pages::Page;
use std::cell::RefCell;
use storage::Edit;
use ui::{Input, Key, Palette, Ui};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::DataExchange::{CloseClipboard, GetClipboardData, OpenClipboard};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, Result, w};

pub const CLASS: PCWSTR = w!("TaskMorph.Settings");

const TIMER_FRAME: usize = 1;
const TIMER_NOTICE: usize = 4;

const FRAME_MS: u32 = 10;
const NOTICE_MS: u32 = 4000;

// Sizes at 96 DPI.
const SIZE: (i32, i32) = (940, 720);
const MIN_SIZE: (i32, i32) = (420, 360);

pub struct Settings {
    hwnd: HWND,
    ui: Ui,
    theme: dwm::Theme,
    page: Page,
    cfg: Config,
    /// The file that `cfg` was read from, with the changes made since.
    text: String,
    unsaved: Vec<Edit>,
    /// What is wrong with the file on disk.
    error: Option<String>,
    notice: Option<String>,
    confirm_reset: bool,
    starts_with_windows: bool,
    initial_startup: bool,
    reset_pending: bool,
    scroll: f32,
    /// Height of the page in the last frame.
    page_height: f32,
    /// The hue gets lost in the file when a color is gray, so it is kept here.
    hsv: Option<(u32, [f32; 3])>,
}

thread_local! {
    static STATE: RefCell<Option<Settings>> = const { RefCell::new(None) };
}

/// Windows can call us while we are inside a system call. Such messages get `None`.
fn with_state<R>(f: impl FnOnce(&mut Settings) -> R) -> Option<R> {
    STATE.with(|cell| cell.try_borrow_mut().ok()?.as_mut().map(f))
}

pub fn run() {
    let mutex = unsafe { CreateMutexW(None, false, w!("Local\\TaskMorph.Settings")) };
    if mutex.is_err() || unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        return show_existing();
    }
    if let Err(e) = open() {
        crate::show_error(&e.to_string());
    }
}

fn show_existing() {
    // It may just be starting.
    for _ in 0..40 {
        if let Ok(hwnd) = unsafe { FindWindowW(CLASS, None) } {
            unsafe {
                if IsIconic(hwnd).as_bool() {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                }
                let _ = SetForegroundWindow(hwnd);
            }
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

fn open() -> Result<()> {
    unsafe {
        let instance: HINSTANCE = GetModuleHandleW(None)?.into();
        let class = WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: CLASS,
            ..Default::default()
        };
        RegisterClassExW(&class);

        // Created on the monitor with the mouse, to get its DPI, and then sized.
        let mut mouse = POINT::default();
        let _ = GetCursorPos(&mut mouse);
        let mut screen = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(
            MonitorFromPoint(mouse, MONITOR_DEFAULTTONEAREST),
            &mut screen,
        );
        let area = screen.rcWork;
        let style = WS_OVERLAPPEDWINDOW;
        let title = windows::core::HSTRING::from(tr(k::TITLE));
        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            CLASS,
            &title,
            style,
            area.left,
            area.top,
            400,
            400,
            None,
            None,
            Some(instance),
            None,
        )?;
        let dpi = GetDpiForWindow(hwnd);
        let fit = |size: i32, room: i32| (size * dpi as i32 / 96).min(room);
        let (width, height) = (
            fit(SIZE.0, area.right - area.left),
            fit(SIZE.1, area.bottom - area.top),
        );
        let x = area.left + (area.right - area.left - width) / 2;
        let y = area.top + (area.bottom - area.top - height) / 2;
        SetWindowPos(
            hwnd,
            None,
            x,
            y,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        )?;

        let theme = dwm::Theme::current();
        let mut state = Settings {
            hwnd,
            ui: Ui::new(Canvas::new(hwnd, dpi)?, palette()),
            theme,
            page: Page::Layout,
            cfg: Config::default(),
            text: config::DEFAULT_TEXT.into(),
            unsaved: Vec::new(),
            error: None,
            notice: None,
            confirm_reset: false,
            starts_with_windows: startup::is_on(),
            initial_startup: startup::is_on(),
            reset_pending: false,
            scroll: 0.0,
            page_height: 0.0,
            hsv: None,
        };

        state.load();
        crate::i18n::select(state.cfg.language);
        let _ = SetWindowTextW(hwnd, &windows::core::HSTRING::from(tr(k::TITLE)));
        decorate(hwnd, state.ui.colors.dark, DWMSBT_MAINWINDOW);
        STATE.set(Some(state));

        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetForegroundWindow(hwnd);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    Ok(())
}

fn palette() -> Palette {
    let dark = dwm::dark_apps();
    Palette::new(dark, dwm::control_accent(dark))
}

/// The running TaskMorph, if there is one.
fn main_window() -> Option<HWND> {
    unsafe { FindWindowW(common::SHELL_CLASS, None) }.ok()
}

fn decorate(hwnd: HWND, dark: bool, backdrop: DWM_SYSTEMBACKDROP_TYPE) {
    let set = |attribute, value: i32| unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            attribute,
            (&raw const value).cast(),
            size_of::<i32>() as u32,
        );
    };
    set(DWMWA_USE_IMMERSIVE_DARK_MODE, i32::from(dark));
    set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND.0);
    set(DWMWA_SYSTEMBACKDROP_TYPE, backdrop.0);
    let all = windows::Win32::UI::Controls::MARGINS {
        cxLeftWidth: -1,
        cxRightWidth: -1,
        cyTopHeight: -1,
        cyBottomHeight: -1,
    };
    let _ = unsafe { DwmExtendFrameIntoClientArea(hwnd, &all) };
}

impl Settings {
    /// Takes over what is on disk.
    fn load(&mut self) {
        let path = config::path();
        let draft = if path.exists() {
            config::read(&path)
        } else {
            Ok(config::DEFAULT_TEXT.to_owned())
        };
        match draft.and_then(|text| Ok((config::parse(&text)?, text))) {
            Ok((cfg, text)) => (self.cfg, self.text, self.error) = (cfg, text, None),
            Err(e) => self.error = Some(tr(k::INVALID).replace("{error}", &e)),
        }
    }

    // Only the in-memory draft changes until Apply is clicked.
    fn set(&mut self, path: Vec<&'static str>, value: config::Input) {
        self.ui.animating = true;
        if self.error.is_some() && self.unsaved.is_empty() {
            // Nothing can be saved until the file is repaired.
            return;
        }
        let changed =
            config::set(&self.text, &path, &value).and_then(|text| Ok((config::parse(&text)?, text)));
        match changed {
            Ok((cfg, text)) => (self.cfg, self.text) = (cfg, text),
            Err(e) => return self.notify(&e),
        }
        self.unsaved.retain(|(p, _)| *p != path);
        self.unsaved.push((path, value));
    }

    fn apply(&mut self) {
        let path = config::path();
        if self.error.is_some() && !self.reset_pending {
            self.notify(tr(k::REPAIR));
            return;
        }
        let result = if self.reset_pending {
            storage::restore_defaults(&path, &self.text)
        } else {
            storage::ensure_exists(&path)
                .map_err(|e| e.to_string())
                .and_then(|_| storage::save(&path, &self.unsaved))
        };
        if let Err(e) = result {
            self.notify(&e);
            return;
        }
        self.reset_pending = false;
        self.unsaved.clear();
        self.load();
        if self.error.is_some() {
            return;
        }
        if self.starts_with_windows != startup::is_on()
            && let Err(e) = startup::set(self.starts_with_windows)
        {
            self.notify(&e);
            return;
        }
        self.initial_startup = self.starts_with_windows;
        self.notify(crate::apply_to_shell());
    }

    fn reset(&mut self) {
        self.unsaved.clear();
        self.text = config::DEFAULT_TEXT.to_owned();
        self.cfg = Config::default();
        self.starts_with_windows = false;
        self.reset_pending = true;
        self.error = None;
        self.notify(tr(k::RESET_PENDING));
    }

    fn notify(&mut self, text: &str) {
        self.notice = Some(text.into());
        unsafe { SetTimer(Some(self.hwnd), TIMER_NOTICE, NOTICE_MS, None) };
        self.ui.animating = true;
    }

    fn refresh_windows_state(&mut self) {
        self.theme = dwm::Theme::current();
        self.ui.colors = palette();
        decorate(self.hwnd, self.ui.colors.dark, DWMSBT_MAINWINDOW);
    }

    fn redraw(&self) {
        let _ = unsafe { InvalidateRect(Some(self.hwnd), None, false) };
    }

    fn on_input(&mut self, change: impl FnOnce(&mut Input)) {
        change(&mut self.ui.input);
        self.redraw();
    }

    fn on_timer(&mut self, id: usize) {
        let _ = unsafe { KillTimer(Some(self.hwnd), id) };
        match id {
            TIMER_NOTICE => self.notice = None,
            _ => {}
        }
        self.redraw();
    }

    fn paint(&mut self) {
        if let Err(e) = self.frame() {
            self.error = Some(e.to_string());
        }
        if self.ui.animating {
            unsafe { SetTimer(Some(self.hwnd), TIMER_FRAME, FRAME_MS, None) };
        }
    }
}

fn key(code: VIRTUAL_KEY) -> Option<Key> {
    let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0.into()) } < 0;
    Some(match code {
        VK_TAB => Key::Tab {
            back: down(VK_SHIFT),
        },
        VK_LEFT => Key::Left,
        VK_RIGHT => Key::Right,
        VK_UP => Key::Up,
        VK_DOWN => Key::Down,
        VK_HOME => Key::Home,
        VK_END => Key::End,
        VK_PRIOR => Key::PageUp,
        VK_NEXT => Key::PageDown,
        VK_RETURN => Key::Enter,
        VK_SPACE => Key::Space,
        VK_ESCAPE => Key::Escape,
        VK_BACK => Key::Backspace,
        VK_DELETE => Key::Delete,
        VK_A if down(VK_CONTROL) => Key::SelectAll,
        _ => return None,
    })
}

fn clipboard_text(hwnd: HWND) -> Option<String> {
    const CF_UNICODETEXT: u32 = 13;
    unsafe {
        OpenClipboard(Some(hwnd)).ok()?;
        let text = GetClipboardData(CF_UNICODETEXT).ok().and_then(|h| {
            let memory = HGLOBAL(h.0);
            let start = GlobalLock(memory).cast::<u16>();
            if start.is_null() {
                return None;
            }
            let all = std::slice::from_raw_parts(start, GlobalSize(memory) / 2);
            let text = String::from_utf16_lossy(all.split(|c| *c == 0).next().unwrap_or(&[]));
            let _ = GlobalUnlock(memory);
            Some(text)
        });
        let _ = CloseClipboard();
        text
    }
}

unsafe extern "system" fn window_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let update_now = || {
        let _ = unsafe { UpdateWindow(hwnd) };
    };
    let mouse = |s: &Settings| {
        let scale = s.ui.canvas.scale();
        (
            f32::from(lp.0 as i16) / scale,
            f32::from((lp.0 >> 16) as i16) / scale,
        )
    };
    match msg {
        WM_PAINT => unsafe {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(hwnd, &mut ps);
            let changed = with_state(|s| {
                let previous = tr(k::TITLE);
                crate::i18n::select(s.cfg.language);
                s.paint();
                previous != tr(k::TITLE)
            });
            if changed == Some(true) {
                let _ = SetWindowTextW(hwnd, &windows::core::HSTRING::from(tr(k::TITLE)));
            }
            let _ = EndPaint(hwnd, &ps);
        },
        WM_ERASEBKGND => return LRESULT(1),
        WM_SIZE => drop(with_state(|s| s.redraw())),
        WM_MOUSEMOVE => {
            with_state(|s| {
                let at = mouse(s);
                s.on_input(|i| i.mouse = at);
            });
            let mut track = TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: hwnd,
                dwHoverTime: 0,
            };
            let _ = unsafe { TrackMouseEvent(&mut track) };
        }
        // While dragging, the mouse may leave.
        WM_MOUSELEAVE if unsafe { GetCapture() } != hwnd => {
            with_state(|s| s.on_input(|i| i.mouse = (-1.0, -1.0)));
        }
        // Every click gets a frame of its own, so that quick ones do not merge.
        WM_LBUTTONDOWN => {
            unsafe { SetCapture(hwnd) };
            with_state(|s| {
                let at = mouse(s);
                s.on_input(|i| (i.mouse, i.pressed) = (at, true));
            });
            update_now();
        }
        WM_LBUTTONUP => {
            with_state(|s| {
                let at = mouse(s);
                s.on_input(|i| (i.mouse, i.released) = (at, true));
            });
            update_now();
            let _ = unsafe { ReleaseCapture() };
        }
        WM_CAPTURECHANGED => drop(with_state(|s| s.on_input(|i| i.released = true))),
        WM_MOUSEWHEEL => {
            let notches = f32::from((wp.0 >> 16) as i16) / 120.0;
            with_state(|s| s.on_input(|i| i.wheel += notches));
        }
        WM_KEYDOWN => {
            if let Some(key) = key(VIRTUAL_KEY(wp.0 as u16)) {
                with_state(|s| s.on_input(|i| i.keys.push(key)));
                update_now();
            }
        }
        WM_CHAR => {
            const CTRL_V: u32 = 0x16;
            let text = match wp.0 as u32 {
                CTRL_V => clipboard_text(hwnd).map(|t| t.trim().to_owned()),
                c => char::from_u32(c)
                    .filter(|c| !c.is_control())
                    .map(String::from),
            };
            if let Some(text) = text {
                with_state(|s| s.on_input(|i| i.typed += &text));
                update_now();
            }
        }
        WM_TIMER => drop(with_state(|s| s.on_timer(wp.0))),
        WM_SETTINGCHANGE | WM_DWMCOLORIZATIONCOLORCHANGED | WM_THEMECHANGED | WM_ACTIVATE => {
            with_state(|s| {
                s.refresh_windows_state();
                s.redraw();
            });
            return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
        }
        WM_DPICHANGED => {
            with_state(|s| s.ui.canvas.set_dpi((wp.0 & 0xffff) as u32));
            // SAFETY: for this message, lparam points to the suggested window rectangle.
            unsafe {
                let r = *(lp.0 as *const RECT);
                let flags = SWP_NOZORDER | SWP_NOACTIVATE;
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    flags,
                );
            }
        }
        // SAFETY: for this message, lparam points to a MINMAXINFO to fill in.
        WM_GETMINMAXINFO => unsafe {
            let dpi = GetDpiForWindow(hwnd) as i32;
            let info = &mut *(lp.0 as *mut MINMAXINFO);
            info.ptMinTrackSize = POINT {
                x: MIN_SIZE.0 * dpi / 96,
                y: MIN_SIZE.1 * dpi / 96,
            };
        },
        WM_CLOSE => {
            // Clicking nowhere finishes a value that is still being typed.
            with_state(|s| s.on_input(|i| (i.mouse, i.pressed) = ((-1.0, -1.0), true)));
            update_now();
            let _ = unsafe { DestroyWindow(hwnd) };
        }
        WM_DESTROY => {
            drop(STATE.take());
            unsafe { PostQuitMessage(0) };
        }
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}
