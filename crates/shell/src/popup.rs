//! A popup and its border are composited in one frame. A native frame on a
//! region-clipped HWND would draw a horizontal line at the reveal boundary.
use super::*;

use std::cell::Cell;
use std::sync::mpsc::{self, Sender};

pub const FRAME: u32 = WM_APP + 0x511;
const OPEN_MS: f32 = 255.;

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
                    std::thread::sleep(Duration::from_millis(15));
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
    image: Vec<u32>,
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
                image: vec![0; (width * height) as usize],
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
                clock: RefCell::new(if motion.as_bool() { clock(hwnd) } else { None }),
                card: RefCell::new(None),
            }
        }
    }

    fn frame(&self, elapsed: Duration) -> (i32, i32) {
        let t = (elapsed.as_secs_f32() * 1000. / OPEN_MS).min(1.);
        let travel = (self.reveal - self.top - 1).max(0);
        // Smoothstep gives both ends zero velocity, even for tall menus.
        let y = self.top + (travel as f32 * (1. - t) * (1. - t) * (1. + 2. * t)).round() as i32;
        (y, (self.reveal - y).clamp(0, self.height))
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
                let n = card.image.len();
                card.image
                    .copy_from_slice(std::slice::from_raw_parts(card.bits, n));
                mask(&mut card.image, self.width, self.height, self.radius);
            }
            drop(cache);
            let _ = EndPaint(hwnd, &ps);
        }
        // Start after the first rasterization, not during window creation.
        if self.start.get().is_none() {
            self.start.set(Some(Instant::now()));
            self.advance(hwnd);
        } else if self.clock.borrow().is_none() {
            self.present(hwnd, self.top, self.height);
        }
    }

    pub fn advance(&self, hwnd: HWND) {
        let Some(start) = self.start.get() else {
            return;
        };
        let (y, visible) = if self.clock.borrow().is_some() {
            self.frame(start.elapsed())
        } else {
            (self.top, self.height)
        };
        self.present(hwnd, y, visible);
        if y == self.top {
            self.clock.borrow_mut().take();
        } else if !self
            .clock
            .borrow()
            .as_ref()
            .is_some_and(|tx| tx.send(()).is_ok())
        {
            self.clock.borrow_mut().take();
            self.present(hwnd, self.top, self.height);
        }
    }

    fn present(&self, hwnd: HWND, y: i32, visible: i32) {
        let cache = self.card.borrow();
        let Some(card) = cache.as_ref() else { return };
        unsafe {
            let pixels = std::slice::from_raw_parts_mut(card.bits, card.image.len());
            reveal_rows(pixels, &card.image, self.width, visible);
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
                    cy: self.height,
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

fn reveal_rows(frame: &mut [u32], image: &[u32], width: i32, visible: i32) {
    let split = (visible * width) as usize;
    frame[..split].copy_from_slice(&image[..split]);
    frame[split..].fill(0);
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

pub fn tick(hwnd: HWND) {
    let _ = unsafe { InvalidateRect(Some(hwnd), None, false) };
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reveal_cuts_through_the_card_without_drawing_a_bottom_border() {
        let mut full = [0xffffffff; 40 * 32];
        mask(&mut full, 40, 32, 6);
        let mut pixels = [0xffffffff; 40 * 32];
        reveal_rows(&mut pixels, &full, 40, 15);
        assert!(pixels[15 * 40..].iter().all(|&p| p == 0));
        assert_eq!(pixels[14 * 40 + 20], 0xffffffff);
        assert_eq!(pixels[0], 0);

        assert_eq!(&pixels[..15 * 40], &full[..15 * 40]);
        assert_ne!(full[31 * 40 + 20], 0xffffffff);
        reveal_rows(&mut pixels, &full, 40, 32);
        assert_eq!(pixels, full);
    }
}
