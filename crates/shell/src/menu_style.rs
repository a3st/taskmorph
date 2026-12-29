//! Fluent app flyout. The Shell owns its command table and the nested message loop.
use super::*;
use std::cell::Cell;
use std::rc::Rc;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Input::KeyboardAndMouse::*;

const CLASS_NAME: PCWSTR = w!("TaskMorph.Shell.JumpList");
const HEADING: u32 = 0x7ffe;

pub fn heading(menu: HMENU, title: &str) {
    unsafe {
        let _ = AppendMenuW(
            menu,
            MF_DISABLED | MF_STRING,
            HEADING as usize,
            &windows::core::HSTRING::from(title),
        );
    }
}

#[derive(Clone, Copy)]
enum Mark {
    Pin,
    Unpin,
    Close,
}

// Device-independent center lines on a 16 x 16 grid. The diagonal stems
// share the same one-pixel optical weight as the Windows flyout.
fn symbol(dc: HDC, cx: i32, cy: i32, size: i32, mark: Mark, ink: u32, bg: u32) {
    let cross = [(3., 3.), (13., 13.), (3., 13.), (13., 3.)];
    let outline = [
        (1., 9.),
        (4., 8.),
        (8., 4.),
        (9., 1.),
        (10., 1.),
        (15., 6.),
        (15., 7.),
        (12., 8.),
        (8., 12.),
        (7., 15.),
        (6., 15.),
        (1., 10.),
        (1., 9.),
    ];
    let mut segments = Vec::with_capacity(14);
    if matches!(mark, Mark::Close) {
        segments.push((cross[0], cross[1]));
        segments.push((cross[2], cross[3]));
    } else {
        segments.extend(outline.windows(2).map(|p| (p[0], p[1])));
        segments.push(((0.5, 15.5), (4., 12.)));
        if matches!(mark, Mark::Unpin) {
            segments.push(((1., 1.), (15., 15.)));
        }
    }
    let factor = 16. / size as f32;
    for y in 0..size {
        for x in 0..size {
            let (px, py) = ((x as f32 + 0.5) * factor, (y as f32 + 0.5) * factor);
            let mut distance = f32::MAX;
            for &((ax, ay), (bx, by)) in &segments {
                let (dx, dy) = (bx - ax, by - ay);
                let t = (((px - ax) * dx + (py - ay) * dy) / (dx * dx + dy * dy)).clamp(0., 1.);
                let (u, v) = (px - ax - dx * t, py - ay - dy * t);
                distance = distance.min(u * u + v * v);
            }
            let coverage = (0.5 + (0.47 - distance.sqrt()) / factor).clamp(0., 1.);
            if coverage > 0. {
                let grey = ((bg & 255) as f32 + ((ink & 255) as f32 - (bg & 255) as f32) * coverage)
                    .round() as u32;
                unsafe {
                    let _ = SetPixelV(
                        dc,
                        cx - size / 2 + x,
                        cy - size / 2 + y,
                        COLORREF(grey * 0x010101),
                    );
                }
            }
        }
    }
}

struct Row {
    id: u32,
    label: String,
    glyph: &'static str,
    pinned: bool,
    heading: bool,
    divider: bool,
    enabled: bool,
    top: i32,
    bottom: i32,
}

fn rows(menu: HMENU, dpi: i32, pinned: bool) -> Vec<Row> {
    let mut list = Vec::new();
    let mut top = scale(4, dpi);
    unsafe {
        for pos in 0..GetMenuItemCount(Some(menu)) {
            let id = GetMenuItemID(menu, pos);
            let flags = GetMenuState(menu, pos as u32, MF_BYPOSITION);
            let divider = flags & MF_SEPARATOR.0 != 0;
            let heading = id == HEADING;
            let enabled = !heading && !divider && flags & (MF_DISABLED.0 | MF_GRAYED.0) == 0;
            let mut buf = [0; 512];
            let n = GetMenuStringW(menu, pos as u32, Some(&mut buf), MF_BYPOSITION).max(0);
            let label = String::from_utf16_lossy(&buf[..n as usize]).replace("&&", "&");
            let glyph = match id {
                appmenu::OPEN => "\u{e8a7}",
                appmenu::TASK..appmenu::SHELL_FIRST => "\u{e8a5}",
                _ => "",
            };
            let bottom = top
                + scale(
                    if divider {
                        5
                    } else if heading {
                        29
                    } else {
                        32
                    },
                    dpi,
                );
            list.push(Row {
                id,
                label,
                glyph,
                pinned,
                heading,
                divider,
                enabled,
                top,
                bottom,
            });
            top = bottom;
        }
    }
    list
}

fn scale(n: i32, dpi: i32) -> i32 {
    (n * dpi + 48) / 96
}

struct Card {
    rows: Vec<Row>,
    width: i32,
    dpi: i32,
    icon: Option<HICON>,
    dark: bool,
    selected: Cell<Option<usize>>,
    dismissed: Cell<bool>,
    slide: Rc<popup::Slide>,
}

impl Card {
    fn draw(&self, dc: HDC) {
        let px = |n| scale(n, self.dpi);
        unsafe {
            let brush = HBRUSH(GetStockObject(DC_BRUSH).0);
            SetDCBrushColor(dc, COLORREF(if self.dark { 0x272727 } else { 0xf8f8f8 }));
            let height = self.rows.last().map_or(0, |row| row.bottom) + px(4);
            FillRect(
                dc,
                &RECT {
                    left: 0,
                    top: 0,
                    right: self.width,
                    bottom: height,
                },
                brush,
            );
            let title_font = if self.rows.iter().any(|row| row.heading) {
                paint::font(px(12),600,paint::TEXT_FACE)
            } else {
                HFONT::default()
            };
            let body_font = paint::font(px(14), 400, paint::TEXT_FACE);
            for (index, row) in self.rows.iter().enumerate() {
                let r = RECT {
                    left: 0,
                    right: self.width,
                    top: row.top,
                    bottom: row.bottom,
                };
                let saved = SaveDC(dc);
                if saved == 0 {
                    continue;
                }
                let dark = self.dark;
                let muted = row.heading || !row.enabled;

                if row.divider {
                    let y = (r.top + r.bottom) / 2;
                    SetDCBrushColor(dc, COLORREF(if dark { 0x454545 } else { 0xdcdcdc }));
                    FillRect(
                        dc,
                        &RECT {
                            left: r.left + px(8),
                            right: r.right - px(8),
                            top: y,
                            bottom: y + 1,
                        },
                        brush,
                    );
                } else {
                    if !muted && self.selected.get() == Some(index) {
                        let old = SelectObject(dc, brush.into());
                        let pen = SelectObject(dc, GetStockObject(NULL_PEN));
                        SetDCBrushColor(dc, COLORREF(if dark { 0x404040 } else { 0xececec }));
                        let _ = RoundRect(
                            dc,
                            r.left + px(4),
                            r.top + 1,
                            r.right - px(4),
                            r.bottom - 1,
                            px(9),
                            px(9),
                        );
                        SelectObject(dc, pen);
                        SelectObject(dc, old);
                    }
                    SetBkMode(dc, TRANSPARENT);
                    let color = match (dark, muted) {
                        (true, true) => 0xbcbcbc,
                        (false, true) => 0x555555,
                        (true, false) => 0xf5f5f5,
                        (false, false) => 0x202020,
                    };
                    SetTextColor(dc, COLORREF(color));
                    if row.id == appmenu::OPEN
                        && let Some(icon) = self.icon
                    {
                        let size = px(16);
                        paint::draw_icon(
                            dc,
                            icon,
                            r.left + (px(48) - size) / 2,
                            (r.top + r.bottom - size) / 2,
                            size,
                        );
                    } else if row.id == SC_CLOSE
                        || row.id == appmenu::LOCAL_PIN
                        || (appmenu::SHELL_FIRST..=0x6fff).contains(&row.id)
                    {
                        let glyph = if row.id == SC_CLOSE {
                            Mark::Close
                        } else if row.pinned {
                            Mark::Unpin
                        } else {
                            Mark::Pin
                        };
                        let bg = if self.selected.get() == Some(index) && !muted {
                            if dark { 0x404040 } else { 0xececec }
                        } else if dark {
                            0x272727
                        } else {
                            0xf8f8f8
                        };
                        symbol(
                            dc,
                            r.left + px(24),
                            (r.top + r.bottom) / 2,
                            px(16),
                            glyph,
                            color,
                            bg,
                        );
                    } else if !row.heading {
                        paint::label(
                            dc,
                            RECT {
                                right: r.left + px(48),
                                ..r
                            },
                            row.glyph,
                            px(16),
                            w!("Segoe Fluent Icons"),
                        );
                    }
                    let mut area = RECT {
                        left: r.left + px(if row.heading { 16 } else { 45 }),
                        right: r.right - px(18),
                        ..r
                    };
                    let font = if row.heading { title_font } else { body_font };
                    if font.is_invalid() {
                        let _ = RestoreDC(dc, saved);
                        continue;
                    }
                    let old = SelectObject(dc, font.into());
                    let mut text: Vec<_> = row.label.encode_utf16().collect();
                    DrawTextW(
                        dc,
                        &mut text,
                        &mut area,
                        DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX | DT_END_ELLIPSIS,
                    );
                    SelectObject(dc, old);
                }

                let _ = RestoreDC(dc, saved);
            }
            for font in [title_font, body_font] {
                if !font.is_invalid() {
                    let _ = DeleteObject(font.into());
                }
            }
        }
    }

    fn hit(&self, x: i32, y: i32) -> Option<usize> {
        if !(0..self.width).contains(&x) {
            return None;
        }
        self.rows
            .iter()
            .position(|row| row.enabled && (row.top..row.bottom).contains(&y))
    }
}

thread_local! {
    static ACTIVE: RefCell<Option<(HWND, Rc<Card>)>> = const { RefCell::new(None) };
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if let Some(result) = popup::closing(hwnd, msg, wp, lp) {
            return result;
        }
        let card = ACTIVE.with_borrow(|slot| {
            slot.as_ref()
                .filter(|(w, _)| *w == hwnd)
                .map(|(_, card)| card.clone())
        });
        let Some(card) = card else {
            return DefWindowProcW(hwnd, msg, wp, lp);
        };
        match msg {
            WM_PAINT => card.slide.paint(hwnd, |dc| card.draw(dc)),
            popup::FRAME => card.slide.advance(hwnd),
            WM_ERASEBKGND => return LRESULT(1),
            WM_CANCELMODE | WM_CLOSE => {
                card.dismissed.set(true);
                let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            }
            WM_TIMER if wp.0 == 1 => {
                // A background panel can get active-thread focus while another
                // process stays foreground. In that case no WM_ACTIVATE is sent
                // when the next click lands in the other process.
                if GetForegroundWindow() == hwnd {
                    let _ = KillTimer(Some(hwnd), 1);
                } else if GetAsyncKeyState(VK_LBUTTON.0 as i32) < 0
                    || GetAsyncKeyState(VK_RBUTTON.0 as i32) < 0
                {
                    let mut cursor = POINT::default();
                    if GetCursorPos(&mut cursor).is_ok() && WindowFromPoint(cursor) != hwnd {
                        card.dismissed.set(true);
                        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
                    }
                }
            }
            WM_ACTIVATE if wp.0 & 0xffff == 0 => {
                card.dismissed.set(true);
                let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        LRESULT(0)
    }
}

fn navigate(rows: &[Row], from: Option<usize>, reverse: bool) -> Option<usize> {
    let n = rows.len();
    let start = from.unwrap_or(if reverse { 0 } else { n.saturating_sub(1) });
    (1..=n)
        .map(|step| {
            if reverse {
                (start + n - step) % n
            } else {
                (start + step) % n
            }
        })
        .find(|i| rows[*i].enabled)
}

// Keep the caller's Shell objects alive until a command is chosen or focus leaves.
fn run(hwnd: HWND, card: &Card) -> u32 {
    unsafe {
        let mut msg = MSG::default();
        let mut pressed = None;
        while !card.dismissed.get() && IsWindow(Some(hwnd)).as_bool() {
            let status = GetMessageW(&mut msg, None, 0, 0).0;
            if status <= 0 {
                if status == 0 {
                    PostQuitMessage(msg.wParam.0 as i32);
                }
                break;
            }
            if card.dismissed.get() || !IsWindow(Some(hwnd)).as_bool() {
                DispatchMessageW(&msg);
                break;
            }
            if msg.message == WM_SYSKEYDOWN && msg.hwnd == hwnd {
                card.dismissed.set(true);
                DispatchMessageW(&msg);
                break;
            }
            if matches!(
                msg.message,
                WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN
            ) && msg.hwnd != hwnd
            {
                card.dismissed.set(true);
                DispatchMessageW(&msg);
                break;
            }
            let old = card.selected.get();
            let mut next = old;
            if msg.hwnd == hwnd {
                match msg.message {
                    WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_LBUTTONUP
                    | WM_RBUTTONUP => {
                        let x = msg.lParam.0 as i16 as i32;
                        let y = (msg.lParam.0 as i32) >> 16;
                        next = card.hit(x, y);
                        if msg.message == WM_MOUSEMOVE {
                            let mut track = TRACKMOUSEEVENT {
                                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                                dwFlags: TME_LEAVE,
                                hwndTrack: hwnd,
                                ..Default::default()
                            };
                            let _ = TrackMouseEvent(&mut track);
                        } else if matches!(msg.message, WM_LBUTTONDOWN | WM_RBUTTONDOWN) {
                            pressed = next;
                        } else if let Some(i) = next
                            && pressed == Some(i)
                        {
                            return card.rows[i].id;
                        }
                    }
                    WM_MOUSELEAVE => next = None,
                    WM_KEYDOWN => match VIRTUAL_KEY(msg.wParam.0 as u16) {
                        VK_ESCAPE => break,
                        VK_UP | VK_DOWN | VK_HOME | VK_END => {
                            let key = VIRTUAL_KEY(msg.wParam.0 as u16);
                            next = navigate(
                                &card.rows,
                                if matches!(key, VK_HOME | VK_END) {
                                    None
                                } else {
                                    old
                                },
                                matches!(key, VK_UP | VK_END),
                            );
                        }
                        VK_RETURN | VK_SPACE => {
                            if let Some(i) = old {
                                return card.rows[i].id;
                            }
                        }
                        _ => {}
                    },
                    _ => {}
                }
            }
            if next != old {
                card.selected.set(next);
                let _ = InvalidateRect(Some(hwnd), None, false);
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        0
    }
}

pub fn track(
    panel: HWND,
    menu: HMENU,
    point: POINT,
    icon: Option<HICON>,
    pinned: bool,
) -> Option<u32> {
    unsafe {
        if ACTIVE.with_borrow(Option::is_some) {
            return Some(0);
        }
        let dpi = GetDpiForWindow(panel).max(96) as i32;
        let px = |n| scale(n, dpi);
        let rows = rows(menu, dpi, pinned);
        let height = rows.last()?.bottom + px(4);
        let mut bar = RECT::default();
        GetWindowRect(panel, &mut bar).ok()?;
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        GetMonitorInfoW(
            MonitorFromWindow(panel, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        )
        .ok()
        .ok()?;
        let screen = monitor.rcMonitor;
        let (reveal, bottom) = placement::flyout_edges(bar);
        // Keep native scrolling for unusually short screens or large text.
        if height > bottom - screen.top || screen.right - screen.left < px(300) {
            return None;
        }
        let width = px(296);
        let x = (point.x - width / 2).clamp(screen.left + px(2), screen.right - width - px(2));
        let y = bottom - height;
        let instance = GetModuleHandleW(None).ok()?.into();
        let class = WNDCLASSW {
            hInstance: instance,
            lpszClassName: CLASS_NAME,
            lpfnWndProc: Some(procedure),
            hCursor: LoadCursorW(None, IDC_ARROW).ok()?,
            ..Default::default()
        };
        if RegisterClassW(&class) == 0 && GetLastError() != ERROR_CLASS_ALREADY_EXISTS {
            return None;
        }
        let hwnd = CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
            CLASS_NAME,
            w!("TaskMorph"),
            WS_POPUP,
            x,
            y,
            width,
            height,
            Some(panel),
            None,
            Some(instance),
            None,
        )
        .ok()?;
        let card = Rc::new(Card {
            rows,
            width,
            dpi,
            icon,
            dark: common::dwm::dark_apps(),
            selected: Cell::new(None),
            dismissed: Cell::new(false),
            slide: Rc::new(popup::Slide::new(hwnd, x, y, width, height, reveal, px(8))),
        });
        ACTIVE.replace(Some((hwnd, card.clone())));
        let _ = ShowWindow(hwnd, SW_SHOW);
        popup::tick(hwnd);
        let _ = UpdateWindow(hwnd);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
        if GetForegroundWindow() != hwnd && IsWindow(Some(hwnd)).as_bool() {
            let _ = SetTimer(Some(hwnd), 1, 30, None);
        }
        let cmd = if GetActiveWindow() == hwnd {
            Some(run(hwnd, &card))
        } else {
            None
        };
        ACTIVE.set(None);
        if IsWindow(Some(hwnd)).as_bool() {
            let _ = KillTimer(Some(hwnd), 1);
            popup::close(hwnd, card.slide.clone());
        }
        cmd
    }
}

#[test]
fn headings_and_separators_are_skipped_at_every_scale() {
    unsafe {
        let menu = CreatePopupMenu().unwrap();
        heading(menu, "Example");
        AppendMenuW(menu, MF_STRING, 10, w!("Document")).unwrap();
        AppendMenuW(menu, MF_SEPARATOR, 0, None).unwrap();
        AppendMenuW(menu, MF_STRING, SC_CLOSE as usize, w!("Close window")).unwrap();
        for dpi in [96, 120, 144, 192] {
            let items = rows(menu, dpi, false);
            assert_eq!(navigate(&items, None, false), Some(1));
            assert_eq!(navigate(&items, Some(1), false), Some(3));
            assert_eq!(navigate(&items, None, true), Some(3));
            assert_eq!(navigate(&items, Some(3), false), Some(1));
            assert_eq!(items[1].bottom - items[1].top, scale(32, dpi));
        }
        DestroyMenu(menu).unwrap();
    }
}
