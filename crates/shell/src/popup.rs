//! A popup and its border are composited in one frame. A native frame on a
//! region-clipped HWND would draw a horizontal line at the reveal boundary.
use super::*;

use std::cell::Cell;
use std::rc::Rc;
use std::sync::mpsc::{self, Sender};

pub const FRAME: u32 = WM_APP + 0x511;
const OPEN_MS: f32 = 190.;
const CLOSE_MS: f32 = 145.;

fn reverse(initial: f32, elapsed: Duration) -> f32 {
    (initial - elapsed.as_secs_f32() * 1000. / CLOSE_MS).max(0.)
}

fn ease(t: f32) -> f32 {
    let v = t.clamp(0., 1.);
    v * v * (3. - 2. * v)
}

// Wait for composition outside the UI thread. Only request the next frame
// after submitting the previous one, so delayed paints cannot build a queue.
fn clock(hwnd: HWND) -> Option<Sender<()>> {
    let (tx, rx) = mpsc::channel();
    let dest = hwnd.0 as isize;
    std::thread::Builder::new()
        .name("TaskMorph popup".into())
        .spawn(move || {
            while rx.recv().is_ok() {
                let at = Instant::now();
                let synced = unsafe { DwmFlush() }.is_ok();
                // Remote sessions can return immediately with no composition.
                if !synced || at.elapsed() < Duration::from_millis(1) {
                    std::thread::sleep(Duration::from_millis(8));
                }
                if unsafe { PostMessageW(Some(HWND(dest as _)), FRAME, WPARAM(0), LPARAM(0)) }
                    .is_err()
                {
                    break;
                }
            }
        })
        .ok()?;
    Some(tx)
}

struct Card {
    mem: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
}

impl Card {
    unsafe fn new(dc: HDC, width: i32, height: i32) -> Option<Self> {
        unsafe {
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let mem = CreateCompatibleDC(Some(dc));
            if mem.is_invalid() {
                return None;
            }
            let Ok(bitmap) = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                let _ = DeleteDC(mem);
                return None;
            };
            let old = SelectObject(mem, bitmap.into());
            Some(Self {
                mem,
                bitmap,
                old,
                bits: bits.cast(),
            })
        }
    }
}

impl Drop for Card {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.mem, self.old);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteDC(self.mem);
        }
    }
}

pub struct Slide {
    x: i32,
    top: i32,
    reveal: i32,
    width: i32,
    height: i32,
    radius: i32,
    start: Cell<Option<Instant>>,
    closing: Cell<Option<(Instant, f32)>>,
    progress: Cell<f32>,
    motion: bool,
    clock: RefCell<Option<Sender<()>>>,
    card: RefCell<Option<Card>>,
}

impl Slide {
    pub fn new(
        hwnd: HWND,
        x: i32,
        top: i32,
        width: i32,
        height: i32,
        reveal: i32,
        radius: i32,
    ) -> Self {
        unsafe {
            let disable = BOOL(1);
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_TRANSITIONS_FORCEDISABLED,
                (&raw const disable).cast(),
                size_of::<BOOL>() as u32,
            );
            let mut motion = BOOL::default();
            let _ = SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                Some((&raw mut motion).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            );
            Self {
                x,
                top,
                reveal,
                width,
                height,
                radius,
                start: Cell::new(None),
                closing: Cell::new(None),
                motion: motion.as_bool(),
                progress: Cell::new(0.),
                clock: RefCell::new(if motion.as_bool() { clock(hwnd) } else { None }),
                card: RefCell::new(None),
            }
        }
    }

    fn frame(&self, progress: f32) -> (i32, i32) {
        let travel = (self.reveal - self.top - 1).max(0);
        let y = self.top + (travel as f32 * (1. - ease(progress))).round() as i32;
        (y, (self.reveal - y).clamp(0, self.height))
    }

    /// Reverse from the last submitted frame if dismissed during entry.
    fn dismiss(&self, hwnd: HWND) -> bool {
        if !self.motion || self.progress.get() <= 0. || self.card.borrow().is_none() {
            return false;
        }
        self.closing
            .set(Some((Instant::now(), self.progress.get())));
        if self.clock.borrow().is_some() {
            return true;
        }
        *self.clock.borrow_mut() = clock(hwnd);
        self.request()
    }

    fn request(&self) -> bool {
        self.clock
            .borrow()
            .as_ref()
            .is_some_and(|tx| tx.send(()).is_ok())
    }

    pub fn paint(&self, hwnd: HWND, draw: impl FnOnce(HDC)) {
        unsafe {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(hwnd, &mut ps);
            let mut cache = self.card.borrow_mut();
            if cache.is_none() {
                *cache = Card::new(dc, self.width, self.height);
            }
            if let Some(card) = cache.as_mut() {
                let saved = SaveDC(card.mem);
                draw(card.mem);
                let _ = RestoreDC(card.mem, saved);
                let _ = GdiFlush();
                // The top-down DIB doubles as the cached, premultiplied surface.
                // DWM crops it to the visible height. Frames only change geometry.
                let pixels =
                    std::slice::from_raw_parts_mut(card.bits, (self.width * self.height) as usize);
                mask(pixels, self.width, self.height, self.radius);
            }
            drop(cache);
            let _ = EndPaint(hwnd, &ps);
        }
        // Start after the first rasterization, not during window creation.
        if self.start.get().is_none() {
            self.start.set(Some(Instant::now()));
            self.advance(hwnd);
        } else {
            // A hover redraw may happen between two motion steps at the same y.
            let (y, visible) = self.frame(self.progress.get());
            self.present(hwnd, y, visible);
        }
    }

    pub fn advance(&self, hwnd: HWND) {
        let Some(start) = self.start.get() else {
            return;
        };
        let progress = if let Some((at, initial)) = self.closing.get() {
            reverse(initial, at.elapsed())
        } else if self.clock.borrow().is_some() {
            (start.elapsed().as_secs_f32() * 1000. / OPEN_MS).min(1.)
        } else {
            1.
        };
        let (y, visible) = self.frame(progress);
        let previous = self.progress.replace(progress);
        // Avoid resubmitting duplicate integer positions at either end of the curve.
        if self.frame(previous).0 != y || previous == 0. {
            self.present(hwnd, y, visible);
        }
        if self.closing.get().is_some() {
            if progress <= 0. || !self.request() {
                self.clock.borrow_mut().take();
                let _ = unsafe { DestroyWindow(hwnd) };
            }
        } else if progress >= 1. || !self.request() {
            self.clock.borrow_mut().take();
            if progress < 1. {
                self.progress.set(1.);
                self.present(hwnd, self.top, self.height);
            }
        }
    }

    fn present(&self, hwnd: HWND, y: i32, visible: i32) {
        let cache = self.card.borrow();
        let Some(card) = cache.as_ref() else { return };
        unsafe {
            let mem = card.mem;
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: 255,
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let _ = UpdateLayeredWindow(
                hwnd,
                None,
                Some(&POINT { x: self.x, y }),
                Some(&SIZE {
                    cx: self.width,
                    cy: visible.max(1),
                }),
                Some(mem),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }
    }
}

// Use the full card for corner distances, never the temporary visible height.
// GDI writes RGB only. Supply premultiplied alpha before handing pixels to DWM.
fn mask(pixels: &mut [u32], width: i32, height: i32, radius: i32) {
    for (y, row) in pixels.chunks_exact_mut(width as usize).enumerate() {
        let dy = (y as i32).min(height - 1 - y as i32);
        for (x, pixel) in row.iter_mut().enumerate() {
            let dx = (x as i32).min(width - 1 - x as i32);
            if dx > radius && dy > radius {
                *pixel |= 0xff000000;
                continue;
            }
            let x = (radius - dx) as f32 - 0.5;
            let y = (radius - dy) as f32 - 0.5;
            let dist = radius as f32 - x.max(0.).hypot(y.max(0.));
            let alpha = (dist + 0.5).clamp(0., 1.);
            let weight = alpha * (0.84 + 0.16 * (dist - 0.5).clamp(0., 1.));
            let channel =
                |shift: u32| ((((*pixel >> shift) & 255) as f32 * weight).round() as u32) << shift;
            *pixel =
                channel(0) | channel(8) | channel(16) | (((alpha * 255.).round() as u32) << 24);
        }
    }
}

// Detach live state immediately. Late messages must never reach a newly
// opened picker or tray, even when it is on another display.
thread_local! {
    static CLOSING: RefCell<Vec<(HWND, Rc<Slide>)>> = const { RefCell::new(Vec::new()) };
}
const FINISH: usize = 0x515;

pub fn close(hwnd: HWND, slide: impl Into<Rc<Slide>>) {
    unsafe {
        if !IsWindow(Some(hwnd)).as_bool() {
            return;
        }
        let slide = slide.into();
        CLOSING.with_borrow_mut(|list| list.push((hwnd, slide.clone())));
        let _ = windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow(hwnd, false);
        if !slide.dismiss(hwnd) || SetTimer(Some(hwnd), FINISH, CLOSE_MS as u32 + 80, None) == 0 {
            let _ = DestroyWindow(hwnd);
        }
    }
}

/// All three popup procedures call this before touching their active model.
pub fn closing(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let slide = CLOSING.with_borrow(|list| {
        list.iter()
            .find(|(owner, _)| *owner == hwnd)
            .map(|(_, slide)| slide.clone())
    })?;
    unsafe {
        match msg {
            FRAME => slide.advance(hwnd),
            WM_PAINT => {
                let _ = ValidateRect(Some(hwnd), None);
            }
            WM_NCHITTEST => return Some(LRESULT(HTTRANSPARENT as isize)),
            WM_TIMER if wp.0 == FINISH => {
                let _ = DestroyWindow(hwnd);
            }
            WM_NCDESTROY => {
                CLOSING.with_borrow_mut(|list| list.retain(|(owner, _)| *owner != hwnd));
                return Some(DefWindowProcW(hwnd, msg, wp, lp));
            }
            WM_CLOSE | WM_CANCELMODE | WM_TIMER => {}
            _ => return Some(DefWindowProcW(hwnd, msg, wp, lp)),
        }
        Some(LRESULT(0))
    }
}

pub fn tick(hwnd: HWND) {
    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn closing_during_opening_starts_at_the_last_frame() {
        let start = 0.6;
        let progress = |elapsed| reverse(start, elapsed);
        assert_eq!(progress(Duration::ZERO), start);
        assert!((0.0..start).contains(&progress(Duration::from_millis(32))));
        assert_eq!(progress(Duration::from_millis(CLOSE_MS as u64)), 0.);
    }

    #[test]
    fn visible_rows_keep_the_original_corner_mask() {
        let mut pixels = [0xffffffff; 40 * 32];
        mask(&mut pixels, 40, 32, 6);
        assert_eq!(pixels[0], 0);
        assert_eq!(pixels[14 * 40 + 20], 0xffffffff);
        assert_ne!(pixels[31 * 40], 0xffffffff);
    }
}
