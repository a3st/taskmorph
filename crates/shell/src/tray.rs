//! TaskMorph notification island. Explorer is never shown to build the grid.
use super::*;
use windows::Win32::UI::Controls::{
    TOOLTIPS_CLASSW, TTF_SUBCLASS, TTM_ADDTOOLW, TTS_ALWAYSTIP, TTS_NOPREFIX, TTTOOLINFOW,
};
use windows::core::PWSTR;

const CLASS_NAME: PCWSTR = w!("TaskMorph.Panel.Overflow");
const ACTIVATE: u32 = WM_APP + 88;
const DISMISS_AFTER_CLICK: usize = ACTIVATE as usize + 1;
const ORDER_ONLY: SET_WINDOW_POS_FLAGS =
    SET_WINDOW_POS_FLAGS(SWP_NOACTIVATE.0 | SWP_NOOWNERZORDER.0 | SWP_NOMOVE.0 | SWP_NOSIZE.0);
const COLUMNS: usize = 5;

struct Grid {
    entries: Vec<notifications::Icon>,
    offset: usize,
    cols: usize,
    rows: usize,
    unit: i32,
    margin: i32,
    width: i32,
    height: i32,
    slide: popup::Slide,
    hover: Option<usize>,
    pointer: Option<(usize, u32)>,
    context: Option<(notifications::Callback, Instant)>,
    flyout: Option<HWND>,
    tooltip: HWND,
    labels: Vec<Vec<u16>>,
}

thread_local! { static POPUP:RefCell<Option<(HWND,Grid)>>=const{RefCell::new(None)}; }

impl Grid {
    fn tile(&self, i: usize) -> RECT {
        let left = self.margin + (i % self.cols) as i32 * self.unit;
        let top = self.margin + (i / self.cols) as i32 * self.unit;
        RECT {
            left,
            top,
            right: left + self.unit,
            bottom: top + self.unit,
        }
    }
    fn hit(&self, p: POINT) -> Option<usize> {
        if p.x < self.margin
            || p.y < self.margin
            || p.x >= self.width - self.margin
            || p.y >= self.height - self.margin
        {
            return None;
        }
        let row = (p.y - self.margin) / self.unit;
        let col = (p.x - self.margin) / self.unit;
        let id = self.offset + row as usize * self.cols + col as usize;
        (id < self.entries.len()).then_some(id)
    }
    fn tips(&mut self, hwnd: HWND) {
        unsafe {
            // Applications can query Shell_NotifyIconGetRect before the click.
            let mut origin = POINT::default();
            if ClientToScreen(hwnd, &mut origin).as_bool() {
                notifications::positions(
                    self.entries
                        .iter()
                        .skip(self.offset)
                        .take(self.cols * self.rows)
                        .enumerate()
                        .map(|(index, icon)| {
                            let mut rect = self.tile(index);
                            let _ = OffsetRect(&mut rect, origin.x, origin.y);
                            (icon.callback, rect)
                        }),
                );
            }
            if !self.tooltip.is_invalid() {
                let _ = DestroyWindow(self.tooltip);
            }
            let Ok(tip) = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE,
                TOOLTIPS_CLASSW,
                None,
                WS_POPUP | WINDOW_STYLE(TTS_ALWAYSTIP | TTS_NOPREFIX),
                0,
                0,
                0,
                0,
                Some(hwnd),
                None,
                None,
                None,
            ) else {
                return;
            };
            self.tooltip = tip;
            for n in 0..(self.rows * self.cols).min(self.entries.len() - self.offset) {
                let mut data = TTTOOLINFOW {
                    cbSize: size_of::<TTTOOLINFOW>() as u32,
                    hwnd,
                    uId: n + 1,
                    uFlags: TTF_SUBCLASS,
                    rect: self.tile(n),
                    lpszText: PWSTR(self.labels[self.offset + n].as_mut_ptr()),
                    ..Default::default()
                };
                SendMessageW(
                    tip,
                    TTM_ADDTOOLW,
                    None,
                    Some(LPARAM((&raw mut data) as isize)),
                );
            }
        }
    }

    fn draw(&self, mem: HDC) {
        unsafe {
            let area = RECT {
                left: 0,
                top: 0,
                right: self.width,
                bottom: self.height,
            };
            let mut scene =
                rune::Surface::new([area, RECT::default(), RECT::default()], self.unit, 0);
            scene.pill(area, 0, 0x00e9dfe5);
            if let Some(i) = self.hover
                && i >= self.offset
                && i < self.offset + self.rows * self.cols
            {
                scene.pill(
                    self.tile(i - self.offset),
                    self.margin,
                    if self.pointer.is_some_and(|(index, _)| index == i) {
                        0x00d3c4d2
                    } else {
                        0x00f6eff5
                    },
                );
            }
            let mut pixels = vec![0; (self.width * self.height) as usize];
            scene.raster(&mut pixels, self.width, self.height);
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: self.width,
                    biHeight: -self.height,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            StretchDIBits(
                mem,
                0,
                0,
                self.width,
                self.height,
                0,
                0,
                self.width,
                self.height,
                Some(pixels.as_ptr().cast()),
                &info,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
            if self.entries.is_empty() {
                SetBkMode(mem, TRANSPARENT);
                SetTextColor(mem, COLORREF(0x00413835));
                paint::label(
                    mem,
                    area,
                    tr(k::NO_ICONS),
                    self.unit * 3 / 10,
                    paint::TEXT_FACE,
                );
            }
            for (n, item) in self
                .entries
                .iter()
                .skip(self.offset)
                .take(self.cols * self.rows)
                .enumerate()
            {
                let cell = self.tile(n);
                let side = self.unit
                    * if self
                        .pointer
                        .is_some_and(|(index, _)| index == n + self.offset)
                    {
                        14
                    } else {
                        16
                    }
                    / 40;
                let pad = (self.unit - side) / 2;
                if notifications::eject(&item.name) {
                    SetBkMode(mem, TRANSPARENT);
                    SetTextColor(mem, COLORREF(0x00413835));
                    paint::label(mem, cell, "\u{e88e}", side, w!("Segoe Fluent Icons"));
                } else {
                    paint::draw_icon(mem, item.handle, cell.left + pad, cell.top + pad, side);
                }
            }
        }
    }
}

fn pick(hwnd: HWND, index: usize, right: bool) {
    let Some((callback, mut bounds)) = POPUP.with_borrow(|s| {
        let grid = &s.as_ref()?.1;
        let icon = grid.entries.get(index)?;
        Some((icon.callback, grid.tile(index.checked_sub(grid.offset)?)))
    }) else {
        return;
    };
    unsafe {
        let mut origin = POINT::default();
        let _ = ClientToScreen(hwnd, &mut origin);
        let _ = OffsetRect(&mut bounds, origin.x, origin.y);
        let mut at = POINT::default();
        if GetCursorPos(&mut at).is_err() || !PtInRect(&bounds, at).as_bool() {
            at.x = (bounds.left + bounds.right) / 2;
            at.y = (bounds.top + bounds.bottom) / 2;
        }
        let _ = KillTimer(Some(hwnd), DISMISS_AFTER_CLICK);
        if right {
            // Yield the topmost band before the asynchronous callback. Windows may
            // delegate the menu to a different process than the icon owner.
            POPUP.with_borrow_mut(|s| {
                if let Some((_, grid)) = s {
                    grid.context = Some((callback, Instant::now()));
                    grid.flyout = None;
                }
            });
            let _ = SetWindowPos(hwnd, Some(HWND_NOTOPMOST), 0, 0, 0, 0, ORDER_ONLY);
            let _ = SetTimer(Some(hwnd), ACTIVATE as usize, 40, None);
        }
        notifications::activate(callback, right, at, bounds);
        if !right {
            // Keep the initiating window alive while the client requests focus.
            // WM_ACTIVATE closes it earlier if the client switches immediately.
            if SetTimer(Some(hwnd), DISMISS_AFTER_CLICK, 320, None) == 0 {
                dismiss(hwnd);
            }
        }
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if let Some(result) = popup::closing(hwnd, msg, wp, lp) {
            return result;
        }
        if msg == WM_CLOSE {
            dismiss(hwnd);
            return LRESULT(0);
        }
        match msg {
            WM_TIMER if wp.0 == DISMISS_AFTER_CLICK => {
                dismiss(hwnd);
            }
            WM_TIMER if wp.0 == ACTIVATE as usize => {
                // A native menu captures clicks even outside its visible bounds.
                let mut info = GUITHREADINFO {
                    cbSize: size_of::<GUITHREADINFO>() as u32,
                    ..Default::default()
                };
                if GetGUIThreadInfo(0, &mut info).is_ok()
                    && info.flags.0 & (GUI_INMENUMODE.0 | GUI_POPUPMENUMODE.0) != 0
                {
                    return LRESULT(0);
                }
                let dismissed = POPUP.with_borrow(|s| {
                    let (_, g) = s.as_ref()?;
                    let (_, click) = g.context?;
                    Some(g.flyout.map_or_else(
                        || click.elapsed() > Duration::from_secs(2),
                        |menu| !IsWindowVisible(menu).as_bool(),
                    ))
                });
                if dismissed == Some(true) && GetForegroundWindow() == hwnd {
                    restore_order(hwnd);
                    return LRESULT(0);
                }
                let down = |key: VIRTUAL_KEY| GetAsyncKeyState(key.0 as i32) < 0;
                let mut cursor = POINT::default();
                let mut area = RECT::default();
                if down(VK_ESCAPE)
                    || (down(VK_MENU) && down(VK_TAB))
                    || ((down(VK_LBUTTON) || down(VK_RBUTTON) || down(VK_MBUTTON))
                        && GetCursorPos(&mut cursor).is_ok()
                        && GetWindowRect(hwnd, &mut area).is_ok()
                        && !PtInRect(&area, cursor).as_bool())
                {
                    dismiss(hwnd);
                }
            }
            WM_ACTIVATE if wp.0 & 0xffff == 0 => {
                if in_context(hwnd) {
                    return LRESULT(0);
                }
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            WM_ACTIVATE => {
                if !in_context(hwnd) {
                    restore_order(hwnd);
                }
            }
            WM_ERASEBKGND => return LRESULT(1),
            popup::FRAME => POPUP.with_borrow(|s| {
                if let Some((owner, popup)) = s
                    && *owner == hwnd
                {
                    popup.slide.advance(hwnd);
                }
            }),
            WM_PAINT => POPUP.with_borrow(|s| {
                if let Some((_, g)) = s {
                    g.slide.paint(hwnd, |mem| g.draw(mem))
                } else {
                    let _ = ValidateRect(Some(hwnd), None);
                }
            }),
            WM_KEYDOWN if wp.0 == VK_ESCAPE.0 as usize => {
                dismiss(hwnd);
            }
            WM_KEYDOWN => {
                let mut selected = None;
                POPUP.with_borrow_mut(|s| {
                    if let Some((_, g)) = s {
                        let n = g.entries.len();
                        if n == 0 {
                            return;
                        }
                        let i = g.hover.unwrap_or(g.offset);
                        let next = match VIRTUAL_KEY(wp.0 as u16) {
                            VK_LEFT => i.saturating_sub(1),
                            VK_RIGHT => (i + 1).min(n - 1),
                            VK_UP => i.saturating_sub(g.cols),
                            VK_DOWN => (i + g.cols).min(n - 1),
                            VK_RETURN | VK_SPACE | VK_APPS => {
                                selected = Some(i);
                                return;
                            }
                            _ => return,
                        };
                        if next < g.offset || next >= g.offset + g.cols * g.rows {
                            g.offset = (next / g.cols).saturating_sub(g.rows - 1) * g.cols;
                            g.tips(hwnd);
                        }
                        g.hover = Some(next);
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                });
                if let Some(i) = selected {
                    let _ = PostMessageW(
                        Some(hwnd),
                        ACTIVATE,
                        WPARAM(i),
                        LPARAM((wp.0 == VK_APPS.0 as usize) as isize),
                    );
                }
            }
            WM_MOUSEWHEEL => POPUP.with_borrow_mut(|s| {
                if let Some((_, g)) = s {
                    let delta = (wp.0 >> 16) as i16;
                    let rows = g.entries.len().div_ceil(g.cols);
                    let start = (g.offset / g.cols) as isize - delta.signum() as isize;
                    g.offset =
                        start.clamp(0, rows.saturating_sub(g.rows) as isize) as usize * g.cols;
                    g.tips(hwnd);
                    g.hover = None;
                    g.pointer = None;
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }),
            0x02a3 => POPUP.with_borrow_mut(|s| {
                if let Some((_, g)) = s {
                    g.hover = None;
                    g.pointer = None;
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }),
            WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONUP => {
                let chosen = POPUP.with_borrow_mut(|s| {
                    let g = &mut s.as_mut()?.1;
                    let p = POINT {
                        x: lp.0 as i16 as i32,
                        y: (lp.0 as i32) >> 16,
                    };
                    let hit = g.hit(p);
                    if g.hover != hit || msg != WM_MOUSEMOVE {
                        if msg == WM_MOUSEMOVE {
                            let mut tracking = TRACKMOUSEEVENT {
                                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                                dwFlags: TME_LEAVE,
                                hwndTrack: hwnd,
                                ..Default::default()
                            };
                            let _ = TrackMouseEvent(&mut tracking);
                        }
                        g.hover = hit;
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    if matches!(msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN) {
                        g.pointer = hit.map(|index| (index, msg))
                    }
                    if matches!(msg, WM_LBUTTONUP | WM_RBUTTONUP)
                        && let Some((index, down)) = g.pointer.take()
                        && hit == Some(index)
                        && matches!(
                            (down, msg),
                            (WM_LBUTTONDOWN, WM_LBUTTONUP) | (WM_RBUTTONDOWN, WM_RBUTTONUP)
                        )
                    {
                        return hit;
                    }
                    None
                });
                if let Some(i) = chosen {
                    let _ = PostMessageW(
                        Some(hwnd),
                        ACTIVATE,
                        WPARAM(i),
                        LPARAM((msg == WM_RBUTTONUP) as isize),
                    );
                }
            }
            ACTIVATE => pick(hwnd, wp.0, lp.0 != 0),
            WM_DESTROY => {
                let tip = POPUP.with_borrow(|s| s.as_ref().map(|(_, g)| g.tooltip));
                if let Some(w) = tip
                    && !w.is_invalid()
                {
                    let _ = DestroyWindow(w);
                }
            }
            WM_NCDESTROY => {
                let old = POPUP.with_borrow_mut(|p| {
                    if p.as_ref().is_some_and(|p| p.0 == hwnd) {
                        p.take()
                    } else {
                        None
                    }
                });
                if old.is_some() {
                    notifications::positions(std::iter::empty());
                }
                drop(old);
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        LRESULT(0)
    }
}

fn in_context(hwnd: HWND) -> bool {
    POPUP.with_borrow(|s| {
        s.as_ref()
            .is_some_and(|(owner, grid)| *owner == hwnd && grid.context.is_some())
    })
}

fn restore_order(hwnd: HWND) {
    POPUP.with_borrow_mut(|s| {
        if let Some((_, grid)) = s {
            grid.context = None;
            grid.flyout = None;
        }
    });
    unsafe {
        let _ = KillTimer(Some(hwnd), ACTIVATE as usize);
        let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, ORDER_ONLY);
    }
}

// A custom menu need not take foreground focus or enter native menu mode.
// Limit changes to a new overlapping popup belonging to the clicked icon.
pub fn menu_shown(window: HWND) {
    let Some((grid, (cb, click))) = POPUP.with_borrow(|p| {
        let (h, g) = p.as_ref()?;
        Some((*h, g.context?))
    }) else {
        return;
    };
    if window == grid || click.elapsed() > Duration::from_secs(2) {
        return;
    }
    unsafe {
        let mut class = [0u16; 16];
        let len = GetClassNameW(window, &mut class) as usize;
        let native = class[..len].iter().copied().eq("#32768".encode_utf16());
        if !native && !cb.owns(window) {
            return;
        }
        let mut menu = RECT::default();
        let mut area = RECT::default();
        let mut overlap = RECT::default();
        if GetWindowRect(window, &mut menu).is_err()
            || GetWindowRect(grid, &mut area).is_err()
            || !IntersectRect(&mut overlap, &menu, &area).as_bool()
        {
            return;
        }
        let fresh = POPUP.with_borrow_mut(|s| {
            let Some((_, g)) = s else { return false };
            g.flyout.replace(window) != Some(window)
        });
        if !fresh {
            return;
        }
        // Windows can host the eject menu in a separate process behind the shell.
        if native {
            let _ = SetWindowPos(
                window,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                ORDER_ONLY | SWP_ASYNCWINDOWPOS,
            );
        } else {
            let _ = SetWindowPos(grid, Some(window), 0, 0, 0, 0, ORDER_ONLY);
        }
    }
}

pub fn init() -> Result<()> {
    unsafe {
        let class = WNDCLASSW {
            hInstance: GetModuleHandleW(None)?.into(),
            lpszClassName: CLASS_NAME,
            lpfnWndProc: Some(procedure),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 {
            return Err(windows::core::Error::from_thread());
        }
    }
    Ok(())
}

fn dismiss(hwnd: HWND) {
    if POPUP.with_borrow(|s| s.as_ref().is_some_and(|(owner, _)| *owner == hwnd)) {
        close();
    }
}

pub fn close() {
    if let Some((hwnd, state)) = POPUP.take() {
        notifications::positions(std::iter::empty());
        unsafe {
            let _ = KillTimer(Some(hwnd), DISMISS_AFTER_CLICK);
            let _ = KillTimer(Some(hwnd), ACTIVATE as usize);
            if !state.tooltip.is_invalid() {
                let _ = DestroyWindow(state.tooltip);
            }
        }
        popup::close(hwnd, state.slide);
    }
}

pub fn open(panel: HWND) {
    unsafe {
        if POPUP.with_borrow(Option::is_some) {
            close();
            return;
        }
        let entries = notifications::snapshot();
        let mut bar = RECT::default();
        if GetWindowRect(panel, &mut bar).is_err() {
            return;
        }
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(
            MonitorFromWindow(panel, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        )
        .as_bool()
        {
            return;
        }
        let dpi = GetDpiForWindow(panel) as i32;
        let dp = |n| (dpi * n + 48) / 96;
        let screen = monitor.rcMonitor;
        let cols = COLUMNS.min(((screen.right - screen.left - dp(12)) / dp(40)).max(1) as usize);
        let (reveal, bottom) = placement::flyout_edges(bar);
        let rows = entries
            .len()
            .div_ceil(cols)
            .max(1)
            .min(((bottom - screen.top - dp(12)) / dp(40)).max(1) as usize);
        let width = cols as i32 * dp(40) + 2 * dp(6);
        let height = rows as i32 * dp(40) + 2 * dp(6);
        let mid = STATE
            .with_borrow(|s| {
                paint::buttons(panel, &s.slots, s.page)
                    .into_iter()
                    .find(|b| b.action == Action::Tray)
                    .map(|b| bar.left + (b.left + b.right) / 2)
            })
            .unwrap_or(bar.right - width / 2);
        let x = (mid - width / 2).clamp(
            screen.left,
            (screen.right - width - dp(12)).max(screen.left),
        );
        let y = (bottom - height).max(screen.top);
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
            CLASS_NAME,
            w!("TaskMorph Tray"),
            WS_POPUP,
            x,
            y,
            width,
            height,
            None,
            None,
            GetModuleHandleW(None).ok().map(Into::into),
            None,
        ) else {
            return;
        };
        let slide = popup::Slide::new(hwnd, x, y, width, height, reveal, dp(8));
        let labels = entries
            .iter()
            .map(|e| e.name.encode_utf16().chain([0]).collect())
            .collect();
        let mut grid = Grid {
            entries,
            offset: 0,
            cols,
            rows,
            unit: dp(40),
            margin: dp(6),
            width,
            height,
            slide,
            hover: None,
            pointer: None,
            context: None,
            flyout: None,
            tooltip: HWND::default(),
            labels,
        };
        grid.tips(hwnd);
        POPUP.with_borrow_mut(|s| *s = Some((hwnd, grid)));
        let _ = ShowWindow(hwnd, SW_SHOW);
        popup::tick(hwnd);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
    }
}
