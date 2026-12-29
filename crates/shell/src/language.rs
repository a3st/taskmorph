//! Keyboard picker for the foreground application. Do not depend on Explorer
//! exposing its input indicator while the native taskbar is hidden.
use super::*;
use windows::Win32::Globalization::{
    GetLocaleInfoW, GetUserDefaultUILanguage, LOCALE_SISO639LANGNAME, LOCALE_SLOCALIZEDDISPLAYNAME,
};
use windows::Win32::System::Registry::*;
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::core::HSTRING;

const NAME: PCWSTR = w!("TaskMorph.Panel.KeyboardPicker");
const PICK: u32 = WM_APP + 55;
struct Layout {
    key: HKL,
    code: String,
    name: String,
    keyboard: String,
}
struct Picker {
    target: HWND,
    thread: u32,
    current: HKL,
    rows: Vec<Layout>,
    dpi: i32,
    width: i32,
    height: i32,
    first: usize,
    limit: usize,
    hover: Option<usize>,
    slide: popup::Slide,
    ru: bool,
}
thread_local! { static PICKER:RefCell<Option<(HWND,Picker)>>=const{RefCell::new(None)}; }

fn locale(id: u32, field: u32) -> String {
    let mut buffer = [0; 160];
    let len = unsafe { GetLocaleInfoW(id, field, Some(&mut buffer)) };
    String::from_utf16_lossy(&buffer[..(len - 1).max(0) as usize])
}

fn code(lang: u32) -> String {
    match lang & 0x3ff {
        9 => "ENG".into(),
        25 => "РУС".into(),
        34 => "УКР".into(),
        _ => locale(lang, LOCALE_SISO639LANGNAME).to_uppercase(),
    }
}

fn description(key: HKL, ru: bool) -> Layout {
    let value = key.0 as usize as u32;
    let lang = value & 0xffff;
    let layout = value >> 16;
    let mut name = locale(lang, LOCALE_SLOCALIZEDDISPLAYNAME);
    let code = code(lang);
    if name.is_empty() {
        name = format!("{lang:04X}")
    }
    let id = if layout == 0 || layout == lang {
        lang
    } else {
        layout
    };
    let mut buf = [0u16; 160];
    let mut bytes = size_of_val(&buf) as u32;
    let path = HSTRING::from(format!(
        "SYSTEM\\CurrentControlSet\\Control\\Keyboard Layouts\\{id:08X}"
    ));
    let keyboard = if id == 0x409 {
        "US".to_string()
    } else if id == 0x419 {
        if ru {
            "Русская".into()
        } else {
            "Russian".into()
        }
    } else if unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            &path,
            w!("Layout Text"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    }
    .is_ok()
    {
        String::from_utf16_lossy(&buf[..buf.iter().position(|&x| x == 0).unwrap_or(buf.len())])
    } else {
        format!("{id:04X}")
    };
    Layout {
        key,
        code,
        name,
        keyboard,
    }
}

// The indicator is a painted region, so give the native tooltip its client bounds.
pub fn install_tip(panel: HWND, height: i32) {
    use windows::Win32::UI::Controls::{
        TOOLTIPS_CLASSW, TTF_SUBCLASS, TTM_ADDTOOLW, TTS_ALWAYSTIP, TTS_NOPREFIX, TTTOOLINFOW,
    };
    let Some(button) = STATE.with_borrow(|s| {
        paint::buttons(panel, &s.slots, s.page)
            .into_iter()
            .find(|b| b.action == Action::Language)
    }) else {
        return;
    };
    unsafe {
        let Ok(tip) = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            TOOLTIPS_CLASSW,
            None,
            WS_POPUP | WINDOW_STYLE(TTS_ALWAYSTIP | TTS_NOPREFIX),
            0,
            0,
            0,
            0,
            Some(panel),
            None,
            None,
            None,
        ) else {
            return;
        };
        let help = if GetUserDefaultUILanguage() == 0x419 {
            w!("Переключить раскладку клавиатуры (Win + Пробел)")
        } else {
            w!("Switch keyboard layout (Win + Spacebar)")
        };
        let mut tool = TTTOOLINFOW {
            cbSize: size_of::<TTTOOLINFOW>() as u32,
            hwnd: panel,
            uId: 1,
            uFlags: TTF_SUBCLASS,
            rect: RECT {
                left: button.left,
                right: button.right,
                top: height / 4,
                bottom: height + height / 4,
            },
            lpszText: windows::core::PWSTR(help.as_ptr().cast_mut()),
            ..Default::default()
        };
        SendMessageW(
            tip,
            TTM_ADDTOOLW,
            None,
            Some(LPARAM((&raw mut tool) as isize)),
        );
    }
}

pub fn indicator() -> String {
    unsafe {
        let tid = GetWindowThreadProcessId(GetForegroundWindow(), None);
        code(GetKeyboardLayout(tid).0 as u32 & 0xffff)
    }
}

fn scale(dpi: i32, n: i32) -> i32 {
    (n * dpi + 48) / 96
}

impl Picker {
    fn dp(&self, x: i32) -> i32 {
        scale(self.dpi, x)
    }
    fn header(&self) -> i32 {
        self.dp(44)
    }
    fn row(&self) -> i32 {
        self.dp(57)
    }
    fn footer(&self) -> i32 {
        self.header() + self.row() * self.limit as i32 + 1
    }
    fn hit(&self, y: i32) -> Option<usize> {
        if y >= self.footer() {
            return Some(self.rows.len());
        }
        if y < self.header() {
            return None;
        }
        let n = ((y - self.header()) / self.row()) as usize;
        (n < self.limit).then_some(self.first + n)
    }

    fn draw(&self, dc: HDC) {
        unsafe {
            let area = RECT {
                left: 0,
                top: 0,
                right: self.width,
                bottom: self.height,
            };
            let dp = |n| self.dp(n);
            let mut scene = rune::Surface::new([area, RECT::default(), RECT::default()], dp(40), 0);
            scene.pill(area, 0, 0x00f6eff3);
            let line = self.footer();
            scene.pill(
                RECT {
                    top: line - 1,
                    bottom: line,
                    ..area
                },
                0,
                0x00dad0d6,
            );
            let row = |i: usize| {
                let top = self.header() + (i - self.first) as i32 * self.row();
                RECT {
                    left: dp(4),
                    right: self.width - dp(4),
                    top,
                    bottom: top + self.row() - 1,
                }
            };
            for i in self.first..self.first + self.limit {
                let r = row(i);
                let active = self.rows[i].key == self.current;
                if active || self.hover == Some(i) {
                    scene.pill(
                        r,
                        dp(5),
                        if self.hover == Some(i) {
                            0x00e3dade
                        } else {
                            0x00e8e0e5
                        },
                    );
                }
                if active {
                    let mid = (r.top + r.bottom) / 2;
                    scene.pill(
                        RECT {
                            left: dp(5),
                            right: dp(8),
                            top: mid - dp(10),
                            bottom: mid + dp(10),
                        },
                        dp(2),
                        0x00c36a00,
                    );
                }
            }
            if self.hover == Some(self.rows.len()) {
                scene.pill(
                    RECT {
                        top: line + 1,
                        ..area
                    },
                    0,
                    0x00e2d9e0,
                )
            }
            let title = if self.ru {
                "Раскладка клавиатуры"
            } else {
                "Keyboard layout"
            };
            let key_name = if self.ru { "Пробел" } else { "Spacebar" };
            let font_for = |sz| {
                CreateFontW(
                    -dp(sz),
                    0,
                    0,
                    0,
                    400,
                    0,
                    0,
                    0,
                    DEFAULT_CHARSET,
                    OUT_DEFAULT_PRECIS,
                    CLIP_DEFAULT_PRECIS,
                    CLEARTYPE_QUALITY,
                    0,
                    w!("Segoe UI"),
                )
            };
            let measure = |value: &str, size| {
                let font = font_for(size);
                let old = SelectObject(dc, font.into());
                let chars: Vec<u16> = value.encode_utf16().collect();
                let mut extent = SIZE::default();
                let _ = GetTextExtentPoint32W(dc, &chars, &mut extent);
                SelectObject(dc, old);
                let _ = DeleteObject(font.into());
                extent.cx
            };
            let badge = dp(16) + measure(title, 14) + dp(9);
            let space = badge + dp(24);
            let key_width = measure(key_name, 11) + dp(8);
            for (x, width) in [(badge, dp(16)), (space, key_width)] {
                let cap = RECT {
                    left: x,
                    top: dp(14),
                    right: x + width,
                    bottom: dp(30),
                };
                scene.pill(cap, dp(3), 0x00c5bec2);
                scene.pill(
                    RECT {
                        left: x + 1,
                        top: cap.top + 1,
                        right: cap.right - 1,
                        bottom: cap.bottom - 1,
                    },
                    dp(3) - 1,
                    0x00f6eff3,
                );
            }
            // Draw four panes explicitly so the Windows key works without an icon font.
            let mark = dp(8);
            let gap = dp(1).max(1);
            let side = ((mark - gap) / 2).max(1);
            let x = badge + (dp(16) - 2 * side - gap) / 2;
            let y = (self.header() - 2 * side - gap) / 2;
            for left in [x, x + side + gap] {
                for top in [y, y + side + gap] {
                    scene.pill(
                        RECT {
                            left,
                            top,
                            right: left + side,
                            bottom: top + side,
                        },
                        0,
                        0x00716b68,
                    );
                }
            }
            let mut pixels = vec![0; (self.width * self.height) as usize];
            scene.raster(&mut pixels, self.width, self.height);
            let bmp = BITMAPINFO {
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
            let _ = StretchDIBits(
                dc,
                0,
                0,
                self.width,
                self.height,
                0,
                0,
                self.width,
                self.height,
                Some(pixels.as_ptr().cast()),
                &bmp,
                DIB_RGB_COLORS,
                SRCCOPY,
            );
            SetBkMode(dc, TRANSPARENT);
            let text =
                |x: i32, y: i32, width: i32, height: i32, value: &str, sz: i32, color: u32| {
                    let mut r = RECT {
                        left: x,
                        top: y,
                        right: x + width,
                        bottom: y + height,
                    };
                    let font = font_for(sz);
                    let prev = SelectObject(dc, font.into());
                    SetTextColor(dc, COLORREF(color));
                    let mut v: Vec<_> = value.encode_utf16().collect();
                    DrawTextW(
                        dc,
                        &mut v,
                        &mut r,
                        DT_SINGLELINE | DT_NOPREFIX | DT_VCENTER | DT_END_ELLIPSIS,
                    );
                    SelectObject(dc, prev);
                    let _ = DeleteObject(font.into());
                };
            text(
                dp(16),
                0,
                badge - dp(18),
                self.header(),
                title,
                14,
                0x00231d1b,
            );
            text(badge + dp(17), 0, dp(9), self.header(), "+", 12, 0x00716b68);
            text(
                space + dp(4),
                0,
                key_width,
                self.header(),
                key_name,
                11,
                0x00716b68,
            );
            for i in self.first..self.first + self.limit {
                let r = row(i);
                let entry = &self.rows[i];
                text(
                    dp(17),
                    r.top + dp(11),
                    dp(32),
                    dp(21),
                    &entry.code,
                    12,
                    0x00231d1b,
                );
                text(
                    dp(50),
                    r.top + dp(11),
                    self.width - dp(60),
                    dp(21),
                    &entry.name,
                    14,
                    0x00231d1b,
                );
                text(
                    dp(50),
                    r.top + dp(32),
                    self.width - dp(60),
                    dp(16),
                    &entry.keyboard,
                    12,
                    0x0057514f,
                );
            }
            text(
                dp(12),
                line,
                self.width - dp(24),
                self.height - line,
                if self.ru {
                    "Дополнительные параметры клавиатуры"
                } else {
                    "More keyboard settings"
                },
                12,
                0x004c4547,
            );
        }
    }
}

fn select(hwnd: HWND, i: usize) {
    let Some((target, tid, keyboard)) = PICKER.with_borrow(|s| {
        let p = &s.as_ref()?.1;
        Some((p.target, p.thread, p.rows.get(i).map(|k| k.key)))
    }) else {
        return;
    };
    unsafe {
        let _ = DestroyWindow(hwnd);
        if let Some(key) = keyboard {
            if !target.is_invalid() && GetWindowThreadProcessId(target, None) == tid {
                let _ = SetForegroundWindow(target);
                let _ = PostMessageW(
                    Some(target),
                    WM_INPUTLANGCHANGEREQUEST,
                    WPARAM(0),
                    LPARAM(key.0 as isize),
                );
            }
        } else {
            ShellExecuteW(
                None,
                w!("open"),
                w!("ms-settings:typing"),
                None,
                None,
                SW_SHOWNORMAL,
            );
        }
    }
}

unsafe extern "system" fn procedure(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_ACTIVATE if wp.0 & 0xffff == 0 => {
                let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
            }
            WM_ERASEBKGND => return LRESULT(1),
            WM_PAINT => PICKER.with_borrow(|s| {
                if let Some((_, p)) = s {
                    p.slide.paint(hwnd, |dc| p.draw(dc));
                } else {
                    let _ = ValidateRect(Some(hwnd), None);
                }
            }),
            popup::FRAME => PICKER.with_borrow(|s| {
                if let Some((owner, popup)) = s
                    && *owner == hwnd
                {
                    popup.slide.advance(hwnd);
                }
            }),
            WM_MOUSELEAVE => {
                let changed = PICKER.with_borrow_mut(|s| {
                    let Some((owner, p)) = s else {
                        return false;
                    };
                    *owner == hwnd && p.hover.take().is_some()
                });
                if changed {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            WM_MOUSEMOVE | WM_LBUTTONUP => {
                if msg == WM_MOUSEMOVE {
                    let mut tracking = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        ..Default::default()
                    };
                    let _ = TrackMouseEvent(&mut tracking);
                }
                let hit = PICKER.with_borrow_mut(|s| {
                    let p = &mut s.as_mut()?.1;
                    let hit = p.hit((lp.0 as i32) >> 16);
                    if p.hover != hit {
                        p.hover = hit;
                        let _ = InvalidateRect(Some(hwnd), None, false);
                    }
                    hit
                });
                if msg == WM_LBUTTONUP
                    && let Some(i) = hit
                {
                    let _ = PostMessageW(Some(hwnd), PICK, WPARAM(i), LPARAM(0));
                }
            }
            WM_KEYDOWN if wp.0 == VK_ESCAPE.0 as usize => {
                let _ = DestroyWindow(hwnd);
            }
            WM_MOUSEWHEEL | WM_KEYDOWN => {
                let mut choice = None;
                PICKER.with_borrow_mut(|s| {
                    if let Some((_, p)) = s {
                        let cursor = p.hover.unwrap_or_else(|| {
                            p.rows.iter().position(|r| r.key == p.current).unwrap_or(0)
                        });
                        if msg == WM_MOUSEWHEEL {
                            let amount = (wp.0 >> 16) as i16;
                            p.first = (p.first as isize - amount.signum() as isize)
                                .clamp(0, (p.rows.len() - p.limit) as isize)
                                as usize;
                            p.hover = None;
                        } else if wp.0 == VK_RETURN.0 as usize {
                            choice = Some(cursor)
                        } else if wp.0 == VK_UP.0 as usize || wp.0 == VK_DOWN.0 as usize {
                            let count = p.rows.len() + 1;
                            let i = if wp.0 == VK_UP.0 as usize {
                                (cursor + count - 1) % count
                            } else {
                                (cursor + 1) % count
                            };
                            if i < p.rows.len() {
                                p.first = p.first.min(i).max((i + 1).saturating_sub(p.limit))
                            }
                            p.hover = Some(i);
                        }
                    }
                });
                if let Some(i) = choice {
                    select(hwnd, i)
                } else {
                    let _ = InvalidateRect(Some(hwnd), None, false);
                }
            }
            PICK => select(hwnd, wp.0),
            WM_NCDESTROY => {
                PICKER.with_borrow_mut(|s| {
                    if s.as_ref().is_some_and(|p| p.0 == hwnd) {
                        s.take();
                    }
                });
                return DefWindowProcW(hwnd, msg, wp, lp);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
        LRESULT(0)
    }
}

pub fn init() -> Result<()> {
    unsafe {
        let class = WNDCLASSW {
            hInstance: GetModuleHandleW(None)?.into(),
            lpszClassName: NAME,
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

pub fn close() {
    if let Some(hwnd) = PICKER.with_borrow(|s| s.as_ref().map(|p| p.0)) {
        let _ = unsafe { DestroyWindow(hwnd) };
    }
}

pub fn open(panel: HWND) -> Result<()> {
    unsafe {
        if let Some(old) = PICKER.with_borrow(|s| s.as_ref().map(|p| p.0)) {
            let _ = DestroyWindow(old);
            return Ok(());
        }
        let target = GetForegroundWindow();
        let thread = GetWindowThreadProcessId(target, None);
        let current = GetKeyboardLayout(thread);
        let n = GetKeyboardLayoutList(None);
        if n < 1 {
            return Ok(());
        }
        let mut keys = vec![HKL::default(); n as usize];
        let count = GetKeyboardLayoutList(Some(&mut keys));
        keys.truncate(count.max(0) as usize);
        let ru = GetUserDefaultUILanguage() == 0x419;
        let rows: Vec<_> = keys.into_iter().map(|key| description(key, ru)).collect();
        if rows.is_empty() {
            return Ok(());
        }
        let mut bar = RECT::default();
        GetWindowRect(panel, &mut bar)?;
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        GetMonitorInfoW(
            MonitorFromWindow(panel, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        )
        .ok()?;
        let dpi = GetDpiForWindow(panel) as i32;
        let dp = |n| scale(dpi, n);
        let screen = monitor.rcMonitor;
        let width = dp(360).min(screen.right - screen.left);
        let (reveal, bottom) = placement::flyout_edges(bar);
        let limit = rows
            .len()
            .min(((bottom - screen.top - dp(98) - 1) / dp(57)).max(1) as usize);
        let height = dp(44) + limit as i32 * dp(57) + 1 + dp(54);
        let left = (bar.right - dp(12) - width).max(screen.left);
        let top = (bottom - height).max(screen.top);
        let hwnd = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
            NAME,
            w!("Keyboard layout"),
            WS_POPUP,
            left,
            top,
            width,
            height,
            Some(panel),
            None,
            Some(GetModuleHandleW(None)?.into()),
            None,
        )?;
        let slide = popup::Slide::new(hwnd, left, top, width, height, reveal, dp(8));
        let first = rows
            .iter()
            .position(|r| r.key == current)
            .unwrap_or(0)
            .saturating_sub(limit.saturating_sub(1));
        PICKER.with_borrow_mut(|s| {
            *s = Some((
                hwnd,
                Picker {
                    target,
                    thread,
                    current,
                    rows,
                    dpi,
                    width,
                    height,
                    first,
                    limit,
                    hover: None,
                    slide,
                    ru,
                },
            ))
        });
        let _ = ShowWindow(hwnd, SW_SHOW);
        popup::tick(hwnd);
        let _ = SetForegroundWindow(hwnd);
        let _ = SetFocus(Some(hwnd));
        Ok(())
    }
}
