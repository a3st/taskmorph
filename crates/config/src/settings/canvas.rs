//! Thin layer over Direct2D and DirectWrite. All coordinates are device-independent pixels.
//!
//! Both libraries are loaded by hand. Linking to them would load them into the background
//! process as well, which never draws with them.

use std::ffi::c_void;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::{Error, GUID, HRESULT, Interface, PCSTR, PCWSTR, Result, s, w};
use windows_numerics::Vector2;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub l: f32,
    pub t: f32,
    pub r: f32,
    pub b: f32,
}

impl Rect {
    pub fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self {
            l: x,
            t: y,
            r: x + w,
            b: y + h,
        }
    }
    pub fn w(self) -> f32 {
        self.r - self.l
    }
    pub fn h(self) -> f32 {
        self.b - self.t
    }
    pub fn center(self) -> (f32, f32) {
        ((self.l + self.r) / 2.0, (self.t + self.b) / 2.0)
    }
    pub fn contains(self, (x, y): (f32, f32)) -> bool {
        x >= self.l && x < self.r && y >= self.t && y < self.b
    }
    /// Smaller by `d` on every side.
    pub fn inset(self, d: f32) -> Self {
        Self {
            l: self.l + d,
            t: self.t + d,
            r: self.r - d,
            b: self.b - d,
        }
    }
    /// Same width, `h` high, in the middle.
    pub fn middle(self, h: f32) -> Self {
        Self::new(self.l, (self.t + self.b - h) / 2.0, self.w(), h)
    }
    /// The `w` wide right end.
    pub fn right(self, w: f32) -> Self {
        Self {
            l: self.r - w,
            ..self
        }
    }
}

impl From<Rect> for D2D_RECT_F {
    fn from(r: Rect) -> Self {
        Self {
            left: r.l,
            top: r.t,
            right: r.r,
            bottom: r.b,
        }
    }
}

/// Straight alpha, 0 to 1.
pub type Rgba = [f32; 4];

fn color([r, g, b, a]: Rgba) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r, g, b, a }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Font {
    Caption,
    Body,
    Strong,
    Title,
    Icon,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Align {
    Left,
    Center,
}

struct Target {
    window: ID2D1HwndRenderTarget,
    brush: ID2D1SolidColorBrush,
}

pub struct Canvas {
    hwnd: HWND,
    factory: ID2D1Factory,
    dwrite: IDWriteFactory,
    formats: Vec<(Font, Align, bool, IDWriteTextFormat)>,
    /// Recreated after the graphics device was lost.
    target: Option<Target>,
    dpi: f32,
}

/// Looks a function up in a system library. The library stays loaded.
fn system_function(library: PCWSTR, name: PCSTR) -> Result<unsafe extern "system" fn() -> isize> {
    unsafe {
        GetProcAddress(
            LoadLibraryExW(library, None, LOAD_LIBRARY_SEARCH_SYSTEM32)?,
            name,
        )
    }
    .ok_or_else(Error::from_thread)
}

impl Canvas {
    pub fn new(hwnd: HWND, dpi: u32) -> Result<Self> {
        type CreateD2d =
            unsafe extern "system" fn(i32, *const GUID, *const c_void, *mut *mut c_void) -> HRESULT;
        type CreateDwrite =
            unsafe extern "system" fn(i32, *const GUID, *mut *mut c_void) -> HRESULT;
        let (mut d2d, mut dwrite) = (std::ptr::null_mut(), std::ptr::null_mut());
        // SAFETY: the types are those of the documented functions, which return the asked interface.
        unsafe {
            let create: CreateD2d =
                std::mem::transmute(system_function(w!("d2d1.dll"), s!("D2D1CreateFactory"))?);
            create(
                D2D1_FACTORY_TYPE_SINGLE_THREADED.0,
                &ID2D1Factory::IID,
                std::ptr::null(),
                &mut d2d,
            )
            .ok()?;
            let create: CreateDwrite = std::mem::transmute(system_function(
                w!("dwrite.dll"),
                s!("DWriteCreateFactory"),
            )?);
            create(
                DWRITE_FACTORY_TYPE_SHARED.0,
                &IDWriteFactory::IID,
                &mut dwrite,
            )
            .ok()?;
            Ok(Self {
                hwnd,
                factory: ID2D1Factory::from_raw(d2d),
                dwrite: IDWriteFactory::from_raw(dwrite),
                formats: Vec::new(),
                target: None,
                dpi: dpi as f32,
            })
        }
    }

    pub fn set_dpi(&mut self, dpi: u32) {
        self.dpi = dpi as f32;
        if let Some(t) = &self.target {
            unsafe { t.window.SetDpi(self.dpi, self.dpi) };
        }
    }

    pub fn scale(&self) -> f32 {
        self.dpi / 96.0
    }

    fn pixels(&self) -> D2D_SIZE_U {
        let mut r = RECT::default();
        let _ = unsafe { GetClientRect(self.hwnd, &mut r) };
        D2D_SIZE_U {
            width: r.right.max(1) as u32,
            height: r.bottom.max(1) as u32,
        }
    }

    /// Starts a frame and returns the size of the window.
    pub fn begin(&mut self) -> Result<(f32, f32)> {
        let size = self.pixels();
        if self.target.is_none() {
            let look = D2D1_RENDER_TARGET_PROPERTIES {
                // Transparent pixels show the window's Mica backdrop.
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: self.dpi,
                dpiY: self.dpi,
                ..Default::default()
            };
            let place = D2D1_HWND_RENDER_TARGET_PROPERTIES {
                hwnd: self.hwnd,
                pixelSize: size,
                ..Default::default()
            };
            unsafe {
                let window = self.factory.CreateHwndRenderTarget(&look, &place)?;
                window.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                let brush = window.CreateSolidColorBrush(&color([0.0; 4]), None)?;
                self.target = Some(Target { window, brush });
            }
        }
        if let Some(t) = &self.target {
            unsafe {
                t.window.Resize(&size)?;
                t.window.BeginDraw();
                t.window.Clear(Some(&color([0.0; 4])));
            }
        }
        Ok((
            size.width as f32 / self.scale(),
            size.height as f32 / self.scale(),
        ))
    }

    /// Shows the frame. Returns false if it has to be drawn again.
    pub fn end(&mut self) -> bool {
        let shown = self
            .target
            .as_ref()
            .is_some_and(|t| unsafe { t.window.EndDraw(None, None) }.is_ok());
        if !shown {
            self.target = None;
        }
        shown
    }

    fn with(&self, fill: Rgba, draw: impl FnOnce(&ID2D1HwndRenderTarget, &ID2D1SolidColorBrush)) {
        if let Some(t) = &self.target
            && fill[3] > 0.0
        {
            unsafe { t.brush.SetColor(&color(fill)) };
            draw(&t.window, &t.brush);
        }
    }

    pub fn fill(&self, r: Rect, radius: f32, fill: Rgba) {
        let shape = D2D1_ROUNDED_RECT {
            rect: r.into(),
            radiusX: radius,
            radiusY: radius,
        };
        self.with(fill, |t, b| unsafe { t.FillRoundedRectangle(&shape, b) });
    }

    /// A line of `width` along the inside of the edge.
    pub fn stroke(&self, r: Rect, radius: f32, width: f32, line: Rgba) {
        let radius = (radius - width / 2.0).max(0.0);
        let shape = D2D1_ROUNDED_RECT {
            rect: r.inset(width / 2.0).into(),
            radiusX: radius,
            radiusY: radius,
        };
        self.with(line, |t, b| unsafe {
            t.DrawRoundedRectangle(&shape, b, width, None)
        });
    }

    pub fn circle(&self, (x, y): (f32, f32), radius: f32, fill: Rgba) {
        self.fill(
            Rect::new(x - radius, y - radius, 2.0 * radius, 2.0 * radius),
            radius,
            fill,
        );
    }

    /// Evenly spaced colors from the left to the right end, or from top to bottom.
    pub fn gradient(&self, r: Rect, radius: f32, colors: &[Rgba], down: bool) {
        let Some(t) = &self.target else { return };
        let last = (colors.len() - 1) as f32;
        let stops: Vec<_> = colors
            .iter()
            .enumerate()
            .map(|(i, c)| D2D1_GRADIENT_STOP {
                position: i as f32 / last,
                color: color(*c),
            })
            .collect();
        let (from, to) = (
            Vector2 { x: r.l, y: r.t },
            if down {
                Vector2 { x: r.l, y: r.b }
            } else {
                Vector2 { x: r.r, y: r.t }
            },
        );
        let line = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: from,
            endPoint: to,
        };
        let shape = D2D1_ROUNDED_RECT {
            rect: r.into(),
            radiusX: radius,
            radiusY: radius,
        };
        unsafe {
            let brush = t
                .window
                .CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                .and_then(|stops| t.window.CreateLinearGradientBrush(&line, None, &stops));
            if let Ok(brush) = brush {
                t.window.FillRoundedRectangle(&shape, &brush);
            }
        }
    }

    pub fn clip(&self, r: Rect) {
        if let Some(t) = &self.target {
            unsafe {
                t.window
                    .PushAxisAlignedClip(&r.into(), D2D1_ANTIALIAS_MODE_ALIASED)
            };
        }
    }

    pub fn unclip(&self) {
        if let Some(t) = &self.target {
            unsafe { t.window.PopAxisAlignedClip() };
        }
    }

    fn format(&mut self, font: Font, align: Align, wrap: bool) -> Option<IDWriteTextFormat> {
        if let Some((.., f)) = self
            .formats
            .iter()
            .find(|(f, a, w, _)| (*f, *a, *w) == (font, align, wrap))
        {
            return Some(f.clone());
        }
        let text = w!("Segoe UI Variable Text");
        let (family, weight, size) = match font {
            Font::Caption => (text, DWRITE_FONT_WEIGHT_NORMAL, 12.0),
            Font::Body => (text, DWRITE_FONT_WEIGHT_NORMAL, 14.0),
            Font::Strong => (text, DWRITE_FONT_WEIGHT_SEMI_BOLD, 14.0),
            Font::Title => (
                w!("Segoe UI Variable Display"),
                DWRITE_FONT_WEIGHT_SEMI_BOLD,
                28.0,
            ),
            Font::Icon => (w!("Segoe Fluent Icons"), DWRITE_FONT_WEIGHT_NORMAL, 16.0),
        };
        let format = unsafe {
            let (style, stretch) = (DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL);
            let f = self
                .dwrite
                .CreateTextFormat(family, None, weight, style, stretch, size, w!("en-us"))
                .ok()?;
            let align = if align == Align::Left {
                DWRITE_TEXT_ALIGNMENT_LEADING
            } else {
                DWRITE_TEXT_ALIGNMENT_CENTER
            };
            f.SetTextAlignment(align).ok()?;
            f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)
                .ok()?;
            f.SetWordWrapping(if wrap {
                DWRITE_WORD_WRAPPING_WRAP
            } else {
                DWRITE_WORD_WRAPPING_NO_WRAP
            })
            .ok()?;
            f
        };
        self.formats.push((font, align, wrap, format.clone()));
        Some(format)
    }

    fn write(&mut self, text: &str, r: Rect, font: Font, align: Align, wrap: bool, ink: Rgba) {
        let Some(format) = self.format(font, align, wrap) else {
            return;
        };
        let text: Vec<u16> = text.encode_utf16().collect();
        self.with(ink, |t, b| unsafe {
            t.DrawText(
                &text,
                &format,
                &r.into(),
                b,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
                DWRITE_MEASURING_MODE_NATURAL,
            );
        });
    }

    /// One line, vertically centered in `r`.
    pub fn text(&mut self, text: &str, r: Rect, font: Font, align: Align, ink: Rgba) {
        self.write(text, r, font, align, false, ink);
    }

    /// As many lines as needed, vertically centered in `r`.
    pub fn paragraph(&mut self, text: &str, r: Rect, font: Font, ink: Rgba) {
        self.write(text, r, font, Align::Left, true, ink);
    }

    pub fn icon(&mut self, glyph: char, r: Rect, ink: Rgba) {
        self.write(
            glyph.encode_utf8(&mut [0; 4]),
            r,
            Font::Icon,
            Align::Center,
            false,
            ink,
        );
    }

    /// Size of `text` when it is at most `width` wide.
    pub fn measure(&mut self, text: &str, font: Font, width: f32) -> (f32, f32) {
        let Some(format) = self.format(font, Align::Left, true) else {
            return (0.0, 0.0);
        };
        let text: Vec<u16> = text.encode_utf16().collect();
        let mut m = DWRITE_TEXT_METRICS::default();
        unsafe {
            if let Ok(layout) = self.dwrite.CreateTextLayout(&text, &format, width, 1000.0) {
                let _ = layout.GetMetrics(&mut m);
            }
        }
        (m.widthIncludingTrailingWhitespace, m.height)
    }
}
