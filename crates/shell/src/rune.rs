//! Rune's software renderer produces premultiplied BGRA for UpdateLayeredWindow.
//! The Win32 host still supplies the icon handles and installed system fonts.
use super::*;
use rune_cpu_boot::{Scene, Target};
use rune_image::pixels::ImageAtlas;
use rune_paint::{Instance, KIND_RECT, KIND_SHADOW, NO_CLIP};
use rune_text::Atlas;

// Atlas storage is shared by every frame on the panel's rendering thread.
thread_local! {
    static ATLASES: (Atlas,ImageAtlas) = (Atlas::new(),ImageAtlas::default());
}

pub struct Surface {
    instances: Vec<Instance>,
    offset: i32,
}

impl Surface {
    pub fn new(bounds: [RECT; 3], height: i32, offset: i32) -> Self {
        Self::styled(
            bounds,
            height,
            offset,
            common::config::Look {
                radius: 12.5,
                color: common::config::Color::Rgba(0xe9ecedff),
                opacity: Some(1.0),
                border_width: 0.,
                ..Default::default()
            },
        )
    }

    pub fn styled(bounds: [RECT; 3], height: i32, offset: i32, look: common::config::Look) -> Self {
        let mut layer = Self {
            instances: Vec::with_capacity(48),
            offset,
        };
        let scale = height as f32 / 48.;
        let radius = (look.radius * scale).min(height as f32 / 2.);
        let width = (look.border_width * scale).min(height as f32 / 2.);
        let style = common::dwm::paint(&look, &theme());
        let rgba = |v: [u8; 4]| v.map(|c| c as f32 / 255.);
        for rect in bounds {
            if rect.right <= rect.left {
                continue;
            }
            let mut shade = rect;
            shade.top += height / 18;
            shade.bottom += height / 18;
            layer.add(
                shade,
                radius,
                [0., 0., 0., 0.22],
                KIND_SHADOW,
                height as f32 * 0.095,
            );
            layer.add(rect, radius, rgba(style.fill), KIND_RECT, 0.);
            if let Some(card) = layer.instances.last_mut() {
                card.border = rgba(style.border);
                card.params[0] = width;
            }
        }
        layer
    }

    fn add(&mut self, r: RECT, radius: f32, fill: [f32; 4], kind: f32, sigma: f32) {
        if r.left >= r.right || r.top >= r.bottom {
            return;
        }
        self.instances.push(Instance {
            rect: [
                r.left as f32,
                (r.top + self.offset) as f32,
                (r.right - r.left) as f32,
                (r.bottom - r.top) as f32,
            ],
            radii: [radius; 4],
            fill,
            border: [0.; 4],
            params: [0., kind, sigma, 1.],
            uv: [0.; 4],
            clip: NO_CLIP,
            fade: [0; 4],
        });
    }

    pub fn pill(&mut self, r: RECT, radius: i32, color: u32) {
        self.pill_opacity(r, radius, color, 1.);
    }

    pub fn pill_opacity(&mut self, r: RECT, radius: i32, color: u32, opacity: f32) {
        let channel = |shift: u32| ((color >> shift) & 255) as f32 / 255.;
        self.add(
            r,
            radius as f32,
            [channel(0), channel(8), channel(16), opacity],
            KIND_RECT,
            0.,
        );
    }

    pub fn raster(&self, pixels: &mut [u32], width: i32, height: i32) {
        let (w, h) = (width as u32, height as u32);
        assert_eq!(pixels.len(), w as usize * h as usize);
        ATLASES.with(|(text, image)| {
            let frame = Scene::new(&self.instances, text, image, (w, h), [0.; 4]).srgb_blend(true);
            // The DIB section is a top-down slice of 32-bit BGRA pixels.
            let bytes = unsafe {
                std::slice::from_raw_parts_mut(
                    pixels.as_mut_ptr().cast::<u8>(),
                    size_of_val(pixels),
                )
            };
            if rune_cpu_boot::paint(&frame, &mut Target::new(bytes, w, h), 1).is_err() {
                pixels.fill(0);
            }
        });
    }
}
