//! Windows theme state, and the colors that follow from it.

use crate::config::{Color, Look, Style};
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::Graphics::Dwm::DwmGetColorizationColor;
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD, RegGetValueW,
};
use windows::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW};
use windows::core::{BOOL, PCWSTR, w};

const PERSONALIZE: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
const ADVANCED: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced");
const ACCENT: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Accent");
const DWM: PCWSTR = w!("Software\\Microsoft\\Windows\\DWM");

fn read_dword(key: PCWSTR, value: PCWSTR) -> Option<u32> {
    let (mut data, mut size) = (0u32, 4u32);
    let out: *mut u32 = &mut data;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key,
            value,
            RRF_RT_REG_DWORD,
            None,
            Some(out.cast()),
            Some(&mut size),
        )
    };
    (status == ERROR_SUCCESS).then_some(data)
}

/// Windows 11 centers the taskbar unless this value says otherwise.
pub fn left_aligned() -> bool {
    read_dword(ADVANCED, w!("TaskbarAl")) == Some(0)
}

/// Apps can use another mode than the taskbar.
pub fn dark_apps() -> bool {
    read_dword(PERSONALIZE, w!("AppsUseLightTheme")) == Some(0)
}

/// The shade of the accent color that Windows uses for switches and sliders.
pub fn control_accent(dark: bool) -> Rgb {
    // Eight colors of 4 bytes, from light to dark. The fourth is the accent color itself.
    let mut shades = [0u8; 32];
    let mut size = shades.len() as u32;
    let out = Some(shades.as_mut_ptr().cast());
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            ACCENT,
            w!("AccentPalette"),
            RRF_RT_REG_BINARY,
            None,
            out,
            Some(&mut size),
        )
    };
    if read != ERROR_SUCCESS || size != 32 {
        return Theme::current().accent;
    }
    let at = if dark { 4 } else { 16 };
    [shades[at], shades[at + 1], shades[at + 2]]
}

pub type Rgb = [u8; 3];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    pub dark: bool,
    pub transparency: bool,
    /// "Show accent color on Start and taskbar". Windows only honours it in dark mode.
    pub accent_bar: bool,
    pub accent: Rgb,
}

impl Theme {
    pub fn current() -> Self {
        let dark = read_dword(PERSONALIZE, w!("SystemUsesLightTheme")) == Some(0);
        // Stored as 0xAABBGGRR.
        let accent =
            read_dword(DWM, w!("AccentColor")).map(|c| [c as u8, (c >> 8) as u8, (c >> 16) as u8]);
        Self {
            dark,
            transparency: read_dword(PERSONALIZE, w!("EnableTransparency")) != Some(0),
            accent_bar: dark && read_dword(PERSONALIZE, w!("ColorPrevalence")) == Some(1),
            accent: accent.or_else(colorization).unwrap_or([0, 120, 212]),
        }
    }
}

fn colorization() -> Option<Rgb> {
    let (mut argb, mut opaque) = (0, BOOL(0));
    unsafe { DwmGetColorizationColor(&mut argb, &mut opaque) }.ok()?;
    Some([(argb >> 16) as u8, (argb >> 8) as u8, argb as u8])
}

/// Final colors for one bar, as straight (not premultiplied) RGBA.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Paint {
    pub fill: [u8; 4],
    pub border: [u8; 4],
    pub acrylic: bool,
}

impl Paint {
    /// Nothing to see, neither fill nor blur nor outline.
    pub fn is_invisible(&self, border_width: f32) -> bool {
        self.fill[3] == 0 && !self.acrylic && (self.border[3] == 0 || border_width <= 0.0)
    }
}

/// Whether the taskbar and other windows may move smoothly.
pub fn animations() -> bool {
    let mut on = BOOL(1);
    let read = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut on).cast()),
            Default::default(),
        )
    };
    (read.is_err() || on.as_bool()) && read_dword(ADVANCED, w!("TaskbarAnimations")) != Some(0)
}

pub fn paint(cfg: &Look, t: &Theme) -> Paint {
    let auto_fill = match (t.accent_bar, t.dark) {
        (true, _) => t.accent.map(|c| (u32::from(c) * 6 / 10) as u8),
        (_, true) => [0x1c; 3],
        (_, false) => [0xee; 3],
    };
    let (rgb, own_alpha) = match cfg.color {
        Color::Auto => (auto_fill, None),
        Color::Accent => (t.accent, None),
        Color::Rgba(c) => {
            let [r, g, b, a] = c.to_be_bytes();
            ([r, g, b], (a != 255).then_some(f32::from(a) / 255.0))
        }
    };
    let acrylic = t.transparency && matches!(cfg.style, Style::Auto | Style::Acrylic);
    let opacity = match cfg.style {
        Style::None => 0.0,
        _ => cfg
            .opacity
            .or(own_alpha)
            .unwrap_or(match (acrylic, t.transparency) {
                (true, _) => 0.7,
                (_, true) => 0.9,
                _ => 1.0,
            }),
    };
    let border = match cfg.border_color {
        Color::Rgba(c) => c.to_be_bytes(),
        Color::Accent => rgba(t.accent, 255),
        Color::Auto if t.accent_bar => rgba(t.accent, 200),
        Color::Auto if t.dark => [255, 255, 255, 48],
        Color::Auto => [0, 0, 0, 40],
    };
    Paint {
        fill: rgba(rgb, (opacity * 255.0).round() as u8),
        border,
        acrylic,
    }
}

fn rgba([r, g, b]: Rgb, a: u8) -> [u8; 4] {
    [r, g, b, a]
}

#[cfg(test)]
mod tests {
    use super::*;

    const DARK: Theme = Theme {
        dark: true,
        transparency: true,
        accent_bar: false,
        accent: [10, 20, 30],
    };

    #[test]
    fn follows_the_system_theme() {
        let cfg = Look::default();
        let dark = paint(&cfg, &DARK);
        assert!(dark.acrylic && dark.fill[0] < 0x40);
        let light = paint(
            &cfg,
            &Theme {
                dark: false,
                ..DARK
            },
        );
        assert!(light.fill[0] > 0xc0);
        let opaque = paint(
            &cfg,
            &Theme {
                transparency: false,
                ..DARK
            },
        );
        assert!(!opaque.acrylic && opaque.fill[3] == 255);
        let accent = paint(
            &cfg,
            &Theme {
                accent_bar: true,
                ..DARK
            },
        );
        assert_eq!(accent.fill[..3], [6, 12, 18]);
    }

    #[test]
    fn explicit_settings_win() {
        let cfg = Look {
            style: Style::Solid,
            color: Color::Rgba(0x010203ff),
            opacity: Some(0.5),
            border_color: Color::Rgba(0x0a0b0c0d),
            ..Look::default()
        };
        let p = paint(&cfg, &DARK);
        assert_eq!(
            (p.fill, p.border, p.acrylic),
            ([1, 2, 3, 128], [10, 11, 12, 13], false)
        );
        assert!(!p.is_invisible(0.0));
        let clear = paint(
            &Look {
                opacity: Some(0.0),
                ..cfg
            },
            &DARK,
        );
        assert!(clear.is_invisible(0.0) && !clear.is_invisible(1.0));
    }
}
