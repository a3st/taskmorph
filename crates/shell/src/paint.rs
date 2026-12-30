use super::*;
use common::config::{Look, Mode};

use preferences::{Items, Search};

use windows::Win32::Globalization::{
    DATE_SHORTDATE, GetDateFormatW, GetTimeFormatW, LOCALE_USER_DEFAULT, TIME_NOSECONDS,
};
use windows::Win32::Networking::WinInet::*;
use windows::Win32::System::Power::*;
use windows::Win32::System::SystemInformation::GetLocalTime;

#[derive(Clone, Copy)]
pub struct Button {
    pub left: i32,
    pub right: i32,
    pub action: Action,
}

#[cfg(test)]
fn layout(
    width: i32,
    h: i32,
    apps: &[Action],
    page: usize,
    items: Items,
    anchor: Option<i32>,
) -> Vec<Button> {
    styled_layout(width, h, apps, page, items, anchor, Look::default())
}

fn styled_layout(
    width: i32,
    h: i32,
    apps: &[Action],
    page: usize,
    items: Items,
    anchor: Option<i32>,
    look: Look,
) -> Vec<Button> {
    let u = (width / 19).min(h).max(1);
    let dp = |n: f32| (n * h as f32 / 48.).round() as i32;
    let margin = dp(look.margin_left).min(width / 8);
    let right_pad = dp(look.margin_right).min(width / 8);
    let padding = dp(look.padding).min(width / 12);
    let gap = if look.mode == Mode::Compact {
        0
    } else {
        dp(look.gap).min(width / 10)
    };
    let mut buttons = vec![Button {
        left: margin,
        right: if items.widgets { margin + u } else { margin },
        action: Action::Widget,
    }];
    let mic = if items.microphone { u * 3 / 4 } else { 0 };
    let tray_width = 5 * u + mic;
    let tray = width - right_pad - tray_width;
    let unit = (u * 7 / 8).max(1);
    let limit = tray - gap;
    let search = if items.search == Search::Icon {
        unit
    } else {
        0
    };
    let mut actions = vec![Action::Start];
    if search > 0 {
        actions.push(Action::Search);
    }
    if items.tasks {
        actions.push(Action::Tasks);
    }
    let fixed = unit * (1 + i32::from(items.tasks)) + search;
    let min_left = buttons[0].right + gap + padding;
    let widget_space = if look.mode == Mode::Compact && items.widgets {
        u + gap
    } else {
        0
    };
    let start = anchor.unwrap_or(min_left);
    let capacity = ((limit - start - padding - fixed) / unit).max(2) as usize;
    if apps.len() > capacity {
        let n = capacity - 1;
        let first = page % apps.len().div_ceil(n) * n;
        actions.extend_from_slice(&apps[first..(first + n).min(apps.len())]);
        actions.push(Action::More);
    } else {
        actions.extend_from_slice(apps);
    }
    let size = fixed + unit * apps.len().min(capacity) as i32;
    let mut left = anchor
        .unwrap_or(if look.mode == Mode::Compact {
            (width - size - tray_width - gap + widget_space) / 2
        } else {
            (width - size) / 2
        })
        .min(limit - padding - size)
        .max(min_left);
    if widget_space > 0 {
        buttons[0].right = left - padding - gap;
        buttons[0].left = buttons[0].right - u;
    }
    let last_slot = left + size - unit;
    for action in actions {
        if action == Action::More {
            left = last_slot;
        }
        buttons.push(Button {
            left,
            right: left
                + if action == Action::Search {
                    search
                } else {
                    unit
                },
            action,
        });
        left = buttons.last().unwrap().right;
    }
    let tray = if look.mode == Mode::Compact {
        (left + gap + padding).min(tray)
    } else {
        tray
    };
    left = tray;
    for (action, right) in [
        (Action::Tray, tray + u * 3 / 4),
        (Action::Microphone, tray + u * 3 / 4 + mic),
        (Action::Language, tray + mic + u * 7 / 4),
        (Action::Quick, tray + mic + u * 13 / 4),
        (Action::Clock, tray + tray_width),
    ] {
        buttons.push(Button {
            left,
            right,
            action,
        });
        left = right;
    }
    buttons
}

// The first paint centers the island. Subsequent changes use only the space
// to its right so Start and the existing buttons stay under the pointer.
struct Dock {
    panel: HWND,
    dimensions: (i32, i32, Items),
    anchor: i32,
    start: Instant,
    from: f32,
    target: i32,
    visible: Vec<Button>,
}

impl Dock {
    fn edge(&mut self, target: i32, now: Instant) -> (i32, bool) {
        let t = (now.duration_since(self.start).as_secs_f32() / 0.225).min(1.);
        let end = self.target as f32;
        let x = end + (self.from - end) * (1. - t).powi(3);
        if self.target != target {
            self.start = now;
            self.from = x;
            self.target = target;
        }
        let edge = x.round() as i32;
        (edge, edge != target)
    }

    fn frame(&mut self, apps: &[Action], page: usize, now: Instant) -> ([RECT; 3], bool) {
        let (width, h, items) = self.dimensions;
        let look = panel_look(self.panel);
        let mut next = styled_layout(width, h, apps, page, items, Some(self.anchor), look);
        let mut bounds = islands(&next, h);
        let padding = (look.padding * h as f32 / 48.)
            .round()
            .min(width as f32 / 12.) as i32;
        bounds[1].left = next[1].left - padding;
        bounds[1].right = next[next.len() - 6].right + padding;
        let (right, moving) = self.edge(bounds[1].right, now);
        bounds[1].right = right;
        let tray = next.len() - 5;
        if look.mode == Mode::Compact {
            let dx = right - bounds[2].left;
            bounds[2].left += dx;
            bounds[2].right += dx;
            for b in &mut next[tray..] {
                b.left += dx;
                b.right += dx;
            }
        }
        let pad = next[1].left - bounds[1].left;
        for b in &mut next[1..tray] {
            b.right = b.right.min(right - pad).max(b.left);
        }
        self.visible = next;
        (bounds, moving)
    }

    fn new(
        panel: HWND,
        dimensions: (i32, i32, Items),
        apps: &[Action],
        page: usize,
        now: Instant,
    ) -> Self {
        let (width, h, items) = dimensions;
        let visible = styled_layout(width, h, apps, page, items, None, panel_look(panel));
        let target = visible[visible.len() - 6].right
            + (panel_look(panel).padding * h as f32 / 48.)
                .round()
                .min(width as f32 / 12.) as i32;
        Self {
            panel,
            dimensions,
            anchor: visible[1].left,
            start: now,
            from: target as f32,
            target,
            visible,
        }
    }
}

thread_local! {
    static DOCKS: RefCell<Vec<Dock>> = const { RefCell::new(Vec::new()) };
}

fn dock_frame(panel: HWND, width: i32, h: i32) -> (Vec<Button>, [RECT; 3]) {
    STATE.with_borrow(|state| {
        DOCKS.with_borrow_mut(|docks| {
            let dimensions = (width, h, state.items);
            let now = Instant::now();
            let index = docks
                .iter()
                .position(|d| d.panel == panel)
                .unwrap_or_else(|| {
                    docks.push(Dock::new(panel, dimensions, &state.slots, state.page, now));
                    docks.len() - 1
                });
            let dock = &mut docks[index];
            if dock.dimensions != dimensions {
                *dock = Dock::new(panel, dimensions, &state.slots, state.page, now);
            }
            let (bounds, moving) = dock.frame(&state.slots, state.page, now);
            if moving {
                unsafe {
                    let _ = SetTimer(Some(panel), 4, 15, None);
                }
            }
            (dock.visible.clone(), bounds)
        })
    })
}

// Hit-test the displayed frame, including partially revealed app buttons.
pub fn buttons(hwnd: HWND, apps: &[Action], page: usize) -> Vec<Button> {
    DOCKS
        .with_borrow(|docks| {
            docks
                .iter()
                .find(|d| d.panel == hwnd)
                .map(|d| d.visible.clone())
        })
        .unwrap_or_else(|| {
            let mut r = RECT::default();
            let _ = unsafe { GetClientRect(hwnd, &mut r) };
            styled_layout(
                r.right,
                body(r.bottom),
                apps,
                page,
                STATE.with_borrow(|s| s.items),
                None,
                panel_look(hwnd),
            )
        })
}

fn islands(buttons: &[Button], h: i32) -> [RECT; 3] {
    let tray = buttons.len() - 5;
    let pad = (buttons[0].right - buttons[0].left) / 16;
    let group = |first: usize, last: usize, p: i32| RECT {
        left: buttons[first].left - p,
        right: buttons[last].right + p,
        top: 0,
        bottom: h,
    };
    [
        group(0, 0, 0),
        group(1, tray - 1, pad),
        group(tray, buttons.len() - 1, 0),
    ]
}

enum Foreground {
    Label(RECT, String, i32, PCWSTR),
    Microphone(RECT, i32),
    Logo(i32, bool),
    Icon(HICON, i32, i32, i32, bool),
}

pub(super) const TEXT_FACE: PCWSTR = w!("Segoe UI Variable Text");

/// Use the same grayscale antialiasing on premultiplied layered surfaces.
pub(super) fn font(size: i32, weight: i32, face: PCWSTR) -> HFONT {
    unsafe {
        CreateFontW(
            -size,
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            0,
            face,
        )
    }
}

pub(super) fn label(dc: HDC, mut area: RECT, text: &str, size: i32, face: PCWSTR) {
    unsafe {
        let font = font(size, 400, face);
        if font.is_invalid() {
            return;
        }
        let old = SelectObject(dc, font.into());
        let mut chars: Vec<_> = text.encode_utf16().collect();
        DrawTextW(
            dc,
            &mut chars,
            &mut area,
            DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
        SelectObject(dc, old);
        let _ = DeleteObject(font.into());
    }
}

// Render the four panes in device pixels. A subpixel edge keeps the spring
// motion smooth even when the logo is only 22 pixels across.
// Signed distances in a 24 x 24 design grid, sampled directly at monitor DPI.
// Compose over the existing tile so the lens interior retains the hover colour.
fn system_icon(action: Action, x: f32, y: f32, press: f32) -> Option<u32> {
    let gradient = |a: u32, b: u32, t: f32| {
        let mix = |n: u32| {
            let first = ((a >> n) & 255) as f32;
            let last = ((b >> n) & 255) as f32;
            (first + (last - first) * t.clamp(0., 1.)).round() as u32
        };
        (mix(16) << 16) | (mix(8) << 8) | mix(0)
    };
    match action {
        Action::Search => {
            let x = x + 1.;
            let y = y + 1.;
            let radius = x.hypot(y);
            let along = ((x + y) * 0.5).clamp(6.0, 10.3);
            if (x - along).hypot(y - along) < 1.65 {
                return Some(0x0076cc);
            }
            if (radius - 8.8).abs() > 1.30 {
                return None;
            }
            let glow = (1. - ((x - 6. + press * 9.).powi(2) + (y + 6.).powi(2)).sqrt() / 11.)
                .clamp(0., 1.);
            Some(gradient(
                gradient(0x0076d4, 0x008af0, 0.5 - y / 18.),
                0x24eca1,
                glow,
            ))
        }
        Action::Tasks => {
            let card = |cx: f32, cy: f32| {
                let dx = (x - cx).abs() - 7.;
                let dy = (y - cy).abs() - 6.;
                dx.max(0.).hypot(dy.max(0.)) <= 2.
            };
            let offset = 3. + 2.5 * press;
            if card(offset, -offset) {
                Some(gradient(0xffffff, 0x98989b, (y + offset + 8.) / 16.))
            } else if card(-offset, offset) {
                Some(gradient(0x454548, 0x111113, (y - offset + 8.) / 16.))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn paint_system_icon(
    pixels: &mut [u32],
    width: i32,
    center: i32,
    mid: i32,
    h: i32,
    action: Action,
    press: f32,
) {
    let factor = h as f32 / 48.0 * (1. - 0.16 * press);
    let extent = (factor * 14.).ceil() as i32;
    for y in mid - extent..mid + extent {
        for x in center - extent..center + extent {
            if x < 0 || x >= width || y < 0 || y >= pixels.len() as i32 / width {
                continue;
            }
            let pixel = &mut pixels[(y * width + x) as usize];
            let mut sum = [0u32; 3];
            for dy in 0..4 {
                for dx in 0..4 {
                    let px = ((x - center) as f32 + (dx as f32 + 0.5) * 0.25) / factor;
                    let py = ((y - mid) as f32 + (dy as f32 + 0.5) * 0.25) / factor;
                    let sample = system_icon(action, px, py, press).unwrap_or(*pixel);
                    for (n, item) in sum.iter_mut().enumerate() {
                        *item += (sample >> (8 * n)) & 255;
                    }
                }
            }
            *pixel = (*pixel & 0xff000000)
                | ((sum[0] + 8) / 16)
                | (((sum[1] + 8) / 16) << 8)
                | (((sum[2] + 8) / 16) << 16);
        }
    }
}

fn start_logo(dc: HDC, center: i32, height: i32, press: f32, sweep: f32, hover: bool) {
    let size = (height * 28 / 48).max(4);
    let half = size as f32 * 0.4 * (1.0 - 0.21 * press);
    let gap = (height as f32 / 48.0).max(1.0) * 0.5;
    let mut pixels = vec![0u32; (size * size) as usize];
    let bg = if hover {
        [244., 255., 246.]
    } else {
        [233., 236., 237.]
    };
    for y in 0..size {
        for x in 0..size {
            let px = (x - size / 2) as f32 + 0.5;
            let py = (y - size / 2) as f32 + 0.5;
            let edge =
                |v: f32| (half - v.abs() + 0.5).clamp(0., 1.) * (v.abs() - gap + 0.5).clamp(0., 1.);
            let coverage = edge(px) * edge(py);
            let d = ((px + py) / (4.0 * half) + 0.5).clamp(0., 1.);
            let light = (1.0 - ((d - sweep) / 0.32).abs()).max(0.).powi(2);
            let rgb = [
                42.0 * (1. - d) + 110. * light,
                194. - 106. * d + 84. * light,
                255. - 38. * d + 38. * light,
            ];
            let mut color = 0u32;
            for k in 0..3 {
                color = (color << 8)
                    | (bg[k] + (rgb[k] - bg[k]) * coverage)
                        .round()
                        .clamp(0., 255.) as u32;
            }
            pixels[(y * size + x) as usize] = color;
        }
    }
    let bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        StretchDIBits(
            dc,
            center - size / 2,
            (height - size) / 2,
            size,
            size,
            0,
            0,
            size,
            size,
            Some(pixels.as_ptr().cast()),
            &bmi,
            DIB_RGB_COLORS,
            SRCCOPY,
        );
    }
}

// Draw at the source resolution, including the actual tile background, then
// filter the composed pixels. Direct DrawIconEx resizing uses nearest neighbours.
pub(super) fn draw_icon(dc: HDC, icon: HICON, x: i32, y: i32, side: i32) {
    unsafe {
        let mut info = ICONINFO::default();
        let mut bm = BITMAP::default();
        if GetIconInfo(icon, &mut info).is_ok() {
            if !info.hbmColor.is_invalid() {
                GetObjectW(
                    info.hbmColor.into(),
                    size_of::<BITMAP>() as i32,
                    Some((&raw mut bm).cast()),
                );
                let _ = DeleteObject(info.hbmColor.into());
            }
            if !info.hbmMask.is_invalid() {
                let _ = DeleteObject(info.hbmMask.into());
            }
        }
        let src = bm.bmWidth;
        if src <= 0 || src == side || src > 512 || bm.bmHeight != src {
            let _ = DrawIconEx(dc, x, y, icon, side, side, 0, None, DI_NORMAL);
            return;
        }
        let tmp = CreateCompatibleDC(Some(dc));
        let bitmap = CreateCompatibleBitmap(dc, src, src);
        let old = SelectObject(tmp, bitmap.into());
        let _ = StretchBlt(tmp, 0, 0, src, src, Some(dc), x, y, side, side, SRCCOPY);
        let _ = DrawIconEx(tmp, 0, 0, icon, src, src, 0, None, DI_NORMAL);
        let mode = SetStretchBltMode(dc, HALFTONE);
        let _ = SetBrushOrgEx(dc, 0, 0, None);
        let _ = StretchBlt(dc, x, y, side, side, Some(tmp), 0, 0, src, src, SRCCOPY);
        SetStretchBltMode(dc, STRETCH_BLT_MODE(mode));
        SelectObject(tmp, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(tmp);
    }
}

// Store the last displayed values so a second switch can reverse mid-animation.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Indicator {
    focus: f32,
    track: f32,
    fill: f32,
}

impl Indicator {
    fn sample(self, end: Self, elapsed: Duration) -> Self {
        let t = (elapsed.as_secs_f32() / 0.185).min(1.0);
        if t >= 1.0 {
            return end;
        }
        let ease = 1.0 - (1.0 - t).powi(3);
        let mix = |a: f32, b: f32| a + (b - a) * ease;
        Self {
            focus: mix(self.focus, end.focus),
            track: mix(self.track, end.track),
            fill: mix(self.fill, end.fill),
        }
    }
}

struct Motion {
    panel: HWND,
    window: HWND,
    start: Instant,
    from: Indicator,
    target: Indicator,
}

thread_local! {
    static MOTION: RefCell<Vec<Motion>> = const { RefCell::new(Vec::new()) };
}

fn indicator(panel: HWND, window: HWND, selected: bool, value: Option<f64>) -> Indicator {
    let target = Indicator {
        focus: if selected { 1. } else { 0. },
        track: if value.is_some() { 1. } else { 0. },
        fill: value.unwrap_or_default().clamp(0., 1.) as f32,
    };
    let now = Instant::now();
    let frame = MOTION.with_borrow_mut(|entries| {
        let Some(m) = entries
            .iter_mut()
            .find(|m| m.panel == panel && m.window == window)
        else {
            entries.push(Motion {
                panel,
                window,
                start: now,
                from: target,
                target,
            });
            return target;
        };
        let current = m.from.sample(m.target, now.duration_since(m.start));
        if target != m.target {
            m.from = current;
            m.target = target;
            m.start = now;
        }
        current
    });
    if frame != target {
        unsafe {
            let _ = SetTimer(Some(panel), 4, 15, None);
        }
    }
    frame
}

pub fn forget(panel: HWND) {
    DOCKS.with_borrow_mut(|v| v.retain(|d| d.panel != panel));
    MOTION.with_borrow_mut(|v| v.retain(|m| m.panel != panel));
}

// Average premultiplied color and coverage together, including transparent edges.
fn average_block(rows: &[u32], stride: usize) -> u32 {
    let mut low = 0;
    let mut high = 0;
    for row in rows.chunks(stride).take(4) {
        for &pixel in &row[..4] {
            low += pixel & 0x00ff00ff;
            high += (pixel >> 8) & 0x00ff00ff;
        }
    }
    (((low + 0x00080008) >> 4) & 0x00ff00ff) | (((high + 0x00080008) << 4) & 0xff00ff00)
}

#[test]
fn icon_edges_keep_partial_coverage() {
    let mut block = [0; 16];
    block[..8].fill(0xffff8000);
    assert_eq!(average_block(&block, 4), 0x80804000);
}

fn smooth_icon(icon: HICON, side: i32) -> Option<Vec<u32>> {
    let size = side * 4;
    let info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: size,
            biHeight: -size,
            biPlanes: 1,
            biBitCount: 32,
            ..Default::default()
        },
        ..Default::default()
    };
    unsafe {
        let mut bits = std::ptr::null_mut();
        let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).ok()?;
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            let _ = DeleteObject(bitmap.into());
            return None;
        }
        let old = SelectObject(dc, bitmap.into());
        let stride = size as usize;
        std::ptr::write_bytes(bits.cast::<u32>(), 0, stride * stride);
        let drawn = DrawIconEx(dc, 0, 0, icon, size, size, 0, None, DI_NORMAL);
        let _ = GdiFlush();
        let pixels = std::slice::from_raw_parts(bits.cast::<u32>(), stride * stride);
        let mut result = Vec::with_capacity((side * side) as usize);
        if drawn.is_ok() {
            for rows in pixels.chunks_exact(stride * 4) {
                for x in (0..stride).step_by(4) {
                    result.push(average_block(&rows[x..], stride));
                }
            }
        }
        let _ = SelectObject(dc, old);
        let _ = DeleteDC(dc);
        let _ = DeleteObject(bitmap.into());
        (!result.is_empty()).then_some(result)
    }
}

fn composite_icon(base: u32, alpha: u8, icon: u32, moving: bool) -> (u32, u8) {
    // Both layers use premultiplied BGRA. Scale the source only during a drag.
    let opacity = if moving { 191 } else { 255 };
    let coverage = ((icon >> 24) * opacity + 127) / 255;
    let channel = |shift: u32| {
        let src = (icon >> shift) & 255;
        let dst = (base >> shift) & 255;
        ((src * opacity + dst * (255 - coverage) + 127) / 255).min(255) << shift
    };
    let out = coverage + (u32::from(alpha) * (255 - coverage) + 127) / 255;
    (channel(0) | channel(8) | channel(16), out as u8)
}

#[test]
fn opaque_icons_only_fade_while_dragging() {
    assert_eq!(composite_icon(0, 100, 0xffff0000, false), (0xff0000, 255));
    assert_eq!(composite_icon(0, 0, 0xffff0000, true), (0xbf0000, 191));
    assert_eq!(composite_icon(0x123456, 100, 0, false), (0x123456, 100));
}

fn blend(a: u32, b: u32, amount: f32) -> u32 {
    let channel = |shift: u32| {
        let x = ((a >> shift) & 255) as f32;
        let y = ((b >> shift) & 255) as f32;
        ((x + (y - x) * amount).round() as u32) << shift
    };
    channel(0) | channel(8) | channel(16)
}

fn drag_left(buttons: &[Button], x: i32, width: i32) -> i32 {
    let mut apps = buttons
        .iter()
        .filter(|b| matches!(b.action, Action::Window(_) | Action::Pin(_)));
    let Some(first) = apps.next() else { return x };
    let last = apps.next_back().unwrap_or(first);
    (x - width / 2).clamp(first.left, (last.right - width).max(first.left))
}

#[test]
fn dragged_tile_stays_between_app_edges() {
    let buttons = [
        Button {
            left: 0,
            right: 40,
            action: Action::Start,
        },
        Button {
            left: 40,
            right: 80,
            action: Action::Pin(0),
        },
        Button {
            left: 80,
            right: 120,
            action: Action::Window(HWND(1 as _)),
        },
        Button {
            left: 120,
            right: 160,
            action: Action::Clock,
        },
    ];
    assert_eq!(drag_left(&buttons, -200, 40), 40);
    assert_eq!(drag_left(&buttons, 90, 40), 70);
    assert_eq!(drag_left(&buttons, 500, 40), 80);
    assert_eq!(drag_left(&buttons[..2], 500, 40), 40);
}

fn render(
    panel: HWND,
    dc: HDC,
    area: RECT,
    buttons: &[Button],
    mouse: POINT,
    surface: &mut rune::Surface,
) -> Vec<Foreground> {
    let layers = RefCell::new(Vec::new());
    let label = |_: HDC, r: RECT, t: &str, size: i32, font: PCWSTR| {
        layers
            .borrow_mut()
            .push(Foreground::Label(r, t.to_owned(), size, font))
    };
    let h = area.bottom;
    let scale = |n: i32| (n * h + 24) / 48;
    let text = |r, t: &str, size| label(dc, r, t, scale(size), TEXT_FACE);
    let glyph = |r, t: &str, size| label(dc, r, t, scale(size), w!("Segoe Fluent Icons"));
    unsafe {
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, COLORREF(0x00312c19));
    }

    MOTION.with_borrow_mut(|v| {
        v.retain(|m| {
            m.panel != panel || buttons.iter().any(|b| b.action == Action::Window(m.window))
        })
    });
    let front = unsafe { GetForegroundWindow() };
    let dragged = STATE.with_borrow(|s| {
        s.drag
            .filter(|d| d.owner == panel && d.active)
            .map(|d| d.source)
    });
    // Paint the moving tile last so it covers the icons sliding underneath.
    for b in buttons
        .iter()
        .filter(|b| Some(b.action) != dragged)
        .chain(buttons.iter().filter(|b| Some(b.action) == dragged))
    {
        let moving = Some(b.action) == dragged;
        let width = b.right - b.left;
        let left = if moving {
            drag_left(buttons, mouse.x, width)
        } else {
            b.left
        };
        let r = RECT {
            left,
            right: left + width,
            ..area
        };
        if b.right <= b.left {
            continue;
        }
        let center = left + width / 2;
        let inset = |dx, dy| RECT {
            left: r.left + dx,
            right: r.right - dx,
            top: dy,
            bottom: h - dy,
        };
        let hover = moving || (dragged.is_none() && unsafe { PtInRect(&r, mouse) }.as_bool());
        let selected = b.action == Action::Window(front)
            || (matches!(b.action,Action::Window(w) if pins::folder(w)) && pins::folder(front));
        let frame = if let Action::Window(window) = b.action {
            Some(indicator(panel, window, selected, progress::get(window)))
        } else {
            None
        };
        let focus = frame.map_or(0., |f| f.focus);
        if hover || focus > 0. {
            surface.pill_opacity(
                inset(scale(2), scale(5)),
                scale(9),
                0x00f6fff4,
                if hover { 1. } else { focus },
            );
        }
        match b.action {
            Action::Start => layers.borrow_mut().push(Foreground::Logo(center, hover)),
            Action::Widget => {
                let box_area = RECT {
                    left: center - scale(11),
                    right: center + scale(11),
                    top: h / 2 - scale(10),
                    bottom: h / 2 + scale(10),
                };
                surface.pill(box_area, scale(4), 0x00ed8a12);
                surface.pill(
                    RECT {
                        left: center + scale(3),
                        right: box_area.right - scale(2),
                        top: box_area.top + scale(2),
                        bottom: box_area.bottom - scale(2),
                    },
                    scale(2),
                    0x00ffd298,
                );
                surface.pill(
                    RECT {
                        left: box_area.left + scale(2),
                        right: center,
                        top: box_area.top + scale(2),
                        bottom: h / 2,
                    },
                    scale(2),
                    0x00fff2d6,
                );
            }
            Action::Search | Action::Tasks => {}
            Action::Microphone => layers
                .borrow_mut()
                .push(Foreground::Microphone(r, scale(16))),
            Action::Language => text(r, &language::indicator(), 12),
            Action::Tray => glyph(r, "\u{e70e}", 14),
            Action::Quick => {
                let mut status = SYSTEM_POWER_STATUS::default();
                let battery = unsafe { GetSystemPowerStatus(&mut status) }.is_ok()
                    && status.BatteryLifePercent <= 100;
                let online =
                    unsafe { InternetGetConnectedState(&mut Default::default(), None) }.is_ok();
                let n = if battery { 3 } else { 2 };
                let part = |i| RECT {
                    left: r.left + (r.right - r.left) * i / n,
                    right: r.left + (r.right - r.left) * (i + 1) / n,
                    ..r
                };
                glyph(part(0), if online { "\u{e839}" } else { "\u{f384}" }, 15);
                glyph(part(1), "\u{e767}", 16);
                if battery {
                    let code = if status.ACLineStatus == 1 {
                        0xe85a
                    } else {
                        0xe850
                    };
                    let icon =
                        char::from_u32(code + (status.BatteryLifePercent as u32 / 10).min(9))
                            .unwrap_or_default();
                    glyph(part(2), &icon.to_string(), 16);
                }
            }
            Action::Clock => {
                let t = unsafe { GetLocalTime() };
                let half = h / 2;
                let mut time = [0; 64];
                let mut date = [0; 64];
                let nt = unsafe {
                    GetTimeFormatW(
                        LOCALE_USER_DEFAULT,
                        TIME_NOSECONDS.0,
                        Some(&t),
                        None,
                        Some(&mut time),
                    )
                };
                let nd = unsafe {
                    GetDateFormatW(
                        LOCALE_USER_DEFAULT,
                        DATE_SHORTDATE.0,
                        Some(&t),
                        None,
                        Some(&mut date),
                    )
                };
                let format = |buf: &[u16], len: i32| {
                    String::from_utf16_lossy(&buf[..(len - 1).max(0) as usize])
                };
                text(
                    RECT {
                        bottom: half + scale(4),
                        ..r
                    },
                    &format(&time, nt),
                    12,
                );
                text(
                    RECT {
                        top: half - scale(3),
                        ..r
                    },
                    &format(&date, nd),
                    12,
                );
            }
            Action::More => glyph(r, "\u{e712}", 18),
            Action::Pin(_) | Action::Window(_) => {
                let icon = match b.action {
                    Action::Window(window) => STATE
                        .with_borrow(|s| {
                            let slot = s.slots.iter().position(|a| *a == b.action)?;
                            let Action::Pin(index) = *s.order.get(slot)? else {
                                return None;
                            };
                            s.pins
                                .get(index)
                                .map(|p| p.icon)
                                .filter(|icon| !icon.is_invalid())
                        })
                        .unwrap_or_else(|| explorer::icon(window)),
                    Action::Pin(i) => {
                        STATE.with_borrow(|s| s.pins.get(i).map(|p| p.icon).unwrap_or_default())
                    }
                    _ => unreachable!(),
                };
                let available = (r.right - r.left - scale(8)).max(0);
                let side = scale(24).min(available);
                if side == 0 {
                    continue;
                }
                layers.borrow_mut().push(Foreground::Icon(
                    icon,
                    center - side / 2,
                    (h - side) / 2,
                    side,
                    moving,
                ));
                if let Some(frame) = frame {
                    let idle = (6. + frame.focus * 10.) * h as f32 / 48.;
                    let full = scale(24).min(available) as f32;
                    let span = ((idle + (full - idle) * frame.track).round() as i32).min(available);
                    let track = RECT {
                        left: center - span / 2,
                        right: center - span / 2 + span,
                        top: h - scale(6),
                        bottom: h - scale(3),
                    };
                    let accent = 0x00c07114;
                    let color = blend(0x0084795c, accent, frame.focus);
                    surface.pill(track, scale(2), blend(color, 0x00cebfac, frame.track));
                    let length = (frame.fill * span as f32).round() as i32;
                    if length > 0 {
                        surface.pill(
                            RECT {
                                right: track.left + length,
                                ..track
                            },
                            scale(2),
                            accent,
                        );
                    }
                }
            }
        }
    }
    layers.into_inner()
}

fn body(height: i32) -> i32 {
    (height * 2 + 1) / 3
}

pub fn draw(hwnd: HWND) {
    unsafe {
        let mut ps = PAINTSTRUCT::default();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut area = RECT::default();
        let _ = GetClientRect(hwnd, &mut area);
        let mem = CreateCompatibleDC(Some(dc));
        let look = panel_look(hwnd);
        let h = body(area.bottom);
        let dp = |n: f32| (n * h as f32 / 48.).round() as i32;
        let pad = (area.bottom - h) / 2;
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: area.right,
                biHeight: -area.bottom,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits = std::ptr::null_mut();
        let Ok(bitmap) = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0) else {
            let _ = DeleteDC(mem);
            let _ = EndPaint(hwnd, &ps);
            return;
        };
        std::ptr::write_bytes(bits.cast::<u32>(), 0, (area.right * area.bottom) as usize);
        let old = SelectObject(mem, bitmap.into());
        let mut mouse = POINT::default();
        let _ = GetCursorPos(&mut mouse);
        let _ = ScreenToClient(hwnd, &mut mouse);
        let (pressed, press, sweep) = STATE.with_borrow(|s| {
            let Some((owner, at, down, action)) = s.press else {
                return (None, 0.0, -1.0);
            };
            if hwnd != owner {
                return (None, 0.0, -1.0);
            }
            let ms = at.elapsed().as_secs_f32() * 1000.0;
            if down {
                (
                    Some(action),
                    (ms / 85.0).min(1.0),
                    -0.3 + (ms / 110.0).min(1.0) * 0.45,
                )
            } else {
                let p = (ms / 220.0).min(1.0);
                (
                    Some(action),
                    (1.0 - p).powi(2) * (p * 5.0).cos(),
                    -0.25 + ms / 300.0,
                )
            }
        });
        mouse.y -= pad;
        let (buttons, mut bounds) = dock_frame(hwnd, area.right, h);
        let trim = dp(look.trim);
        for r in &mut bounds {
            r.top += trim;
            r.bottom -= trim;
        }
        if matches!(look.mode, Mode::FullWidth | Mode::Compact) {
            if look.mode == Mode::FullWidth || buttons[0].right > buttons[0].left {
                bounds[1].left = buttons[0].left;
            }
            bounds[1].right = bounds[2].right;
            bounds[0] = RECT::default();
            bounds[2] = RECT::default();
        }
        let mut surface = rune::Surface::styled(bounds, h, pad, look);
        let ink = render(
            hwnd,
            mem,
            RECT { bottom: h, ..area },
            &buttons,
            mouse,
            &mut surface,
        );
        let len = (area.right * area.bottom) as usize;
        let pixels = std::slice::from_raw_parts_mut(bits.cast::<u32>(), len);
        surface.raster(pixels, area.right, area.bottom);
        // GDI may reset alpha when painting native glyphs. Preserve Rune's
        // coverage instead of making a transparent hole in the middle of a glyph.
        let mut alpha: Vec<_> = pixels.iter().map(|p| (p >> 24) as u8).collect();
        let _ = SetViewportOrgEx(mem, 0, pad, None);
        for layer in ink {
            match layer {
                Foreground::Label(r, value, size, font) => label(mem, r, &value, size, font),
                Foreground::Microphone(r, size) => {
                    let old = SetTextColor(mem, COLORREF(0x00c07114));
                    label(mem, r, "\u{e720}", size, w!("Segoe Fluent Icons"));
                    SetTextColor(mem, old);
                }
                Foreground::Logo(x, hover) => {
                    if pressed == Some(Action::Start) {
                        start_logo(mem, x, h, press, sweep, hover)
                    } else {
                        start_logo(mem, x, h, 0., -1., hover)
                    }
                }
                Foreground::Icon(icon, x, y, side, moving) => {
                    if side <= 0 || x < 0 || x + side > area.right {
                        continue;
                    }
                    let Some(image) = smooth_icon(icon, side) else {
                        draw_icon(mem, icon, x, y, side);
                        continue;
                    };
                    let _ = GdiFlush();
                    let pixels = std::slice::from_raw_parts_mut(bits.cast::<u32>(), len);
                    for (dy, line) in image.chunks_exact(side as usize).enumerate() {
                        let row = y + pad + dy as i32;
                        if !(0..area.bottom).contains(&row) {
                            continue;
                        }
                        let start = (row * area.right + x) as usize;
                        for (i, &source) in line.iter().enumerate() {
                            let index = start + i;
                            (pixels[index], alpha[index]) =
                                composite_icon(pixels[index], alpha[index], source, moving);
                        }
                    }
                }
            }
        }
        let _ = SetViewportOrgEx(mem, 0, 0, None);
        let _ = GdiFlush();
        let pixels = std::slice::from_raw_parts_mut(bits.cast::<u32>(), len);
        for (pixel, a) in pixels.iter_mut().zip(alpha) {
            *pixel = (*pixel & 0x00ffffff) | (u32::from(a) << 24);
        }
        for button in &buttons {
            if matches!(button.action, Action::Search | Action::Tasks) {
                let amount = if pressed == Some(button.action) {
                    press
                } else {
                    0.
                };
                paint_system_icon(
                    pixels,
                    area.right,
                    (button.left + button.right) / 2,
                    pad + h / 2,
                    h,
                    button.action,
                    amount,
                );
            }
        }
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: 255,
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        let size = SIZE {
            cx: area.right,
            cy: area.bottom,
        };
        let _ = UpdateLayeredWindow(
            hwnd,
            None,
            None,
            Some(&size),
            Some(mem),
            Some(&POINT::default()),
            COLORREF(0),
            Some(&blend),
            ULW_ALPHA,
        );
        SelectObject(mem, old);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteDC(mem);
        let _ = EndPaint(hwnd, &ps);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_and_progress_reverse_without_jumping() {
        let idle = Indicator {
            focus: 0.,
            track: 0.,
            fill: 0.,
        };
        let active = Indicator {
            focus: 1.,
            track: 1.,
            fill: 0.75,
        };
        let mid = idle.sample(active, Duration::from_millis(75));
        assert!(mid.focus > 0. && mid.focus < 1.);
        assert!(mid.fill > 0. && mid.fill < active.fill);
        assert_eq!(mid.sample(idle, Duration::ZERO), mid);
        assert_eq!(mid.sample(idle, Duration::from_millis(190)), idle);
    }

    #[test]
    fn microphone_only_takes_space_during_capture() {
        for active in [false, true] {
            let items = Items {
                microphone: active,
                ..Items::default()
            };
            let buttons = layout(1920, 48, &[], 0, items, None);
            let mic = buttons
                .iter()
                .find(|b| b.action == Action::Microphone)
                .unwrap();
            let language = buttons
                .iter()
                .find(|b| b.action == Action::Language)
                .unwrap();
            assert_eq!(mic.right - mic.left, if active { 36 } else { 0 });
            assert_eq!(mic.right, language.left);
        }
    }

    #[test]
    fn compact_groups_widget_start_and_tray() {
        let items = Items {
            search: Search::Icon,
            tasks: true,
            microphone: false,
            widgets: true,
        };
        let look = Look {
            mode: Mode::Compact,
            ..Look::default()
        };
        let buttons = styled_layout(1920, 48, &[], 0, items, None, look);
        let tray = buttons.len() - 5;
        let padding = look.padding.round() as i32;
        let gap = 0;
        assert_eq!(buttons[1].left - padding - buttons[0].right, gap);
        assert_eq!(buttons[tray].left - buttons[tray - 1].right - padding, gap);
        assert!((buttons[0].left + buttons.last().unwrap().right - 1920).abs() <= 1);
    }

    #[test]
    fn search_settings_control_width_and_hit_testing() {
        for (search, width) in [
            (Search::Hidden, 0),
            (Search::Icon, 42),
            (Search::Label, 0),
            (Search::Box, 0),
        ] {
            let items = Items {
                search,
                tasks: false,
                microphone: false,
                widgets: false,
            };
            let list = layout(1920, 48, &[], 0, items, None);
            assert!(!list.iter().any(|b| b.action == Action::Tasks));
            assert_eq!(list[0].left, list[0].right);
            assert_eq!(
                list.iter()
                    .find(|b| b.action == Action::Search)
                    .map_or(0, |b| b.right - b.left),
                width
            );
        }
    }

    #[test]
    fn compositing_leaves_desktop_gaps_transparent() {
        let w = 1920;
        let h = 72;
        let mut pixels = vec![0x00ed_ece9; (w * h) as usize];
        let bounds = islands(&layout(w, body(h), &[], 0, Items::default(), None), body(h));
        rune::Surface::new(bounds, body(h), (h - body(h)) / 2).raster(&mut pixels, w, h);
        let alpha = |x: i32, y: i32| pixels[(y * w + x) as usize] >> 24;
        assert_eq!(alpha(w / 2, h / 2), 255);
        assert!(alpha(w / 2, 62) > 0 && alpha(w / 2, 62) < 255);
        assert_eq!(alpha(w / 4, h / 2), 0);
        for row in pixels.chunks_exact(w as usize) {
            for x in [0, w / 4, 3 * w / 4, w - 1] {
                assert_eq!(row[x as usize], 0);
            }
            for &pixel in row {
                let a = pixel >> 24;
                assert!([0, 8, 16].iter().all(|shift| (pixel >> shift) & 255 <= a));
            }
        }
    }

    #[test]
    fn dock_grows_right_and_reverses_at_the_current_edge() {
        let start = Instant::now();
        let apps = [Action::Window(HWND(1 as _)), Action::Window(HWND(2 as _))];
        let mut dock = Dock::new(
            HWND::default(),
            (1920, 48, Items::default()),
            &apps[..1],
            0,
            start,
        );
        let (initial, _) = dock.frame(&apps[..1], 0, start);
        let (first, moving) = dock.frame(&apps, 0, start);
        assert!(moving);
        assert_eq!(first, initial);
        let new_slot = &dock.visible[dock.visible.len() - 6];
        assert_eq!(new_slot.left, new_slot.right);
        let mid = start + Duration::from_millis(65);
        let (grown, _) = dock.frame(&apps, 0, mid);
        assert!(grown[1].right > initial[1].right && grown[1].right < initial[1].right + 42);
        assert_eq!(grown[1].left, initial[1].left);
        assert_eq!(grown[2], initial[2]);
        assert_eq!(dock.frame(&apps[..1], 0, mid).0, grown);
        let (shrunk, _) = dock.frame(&apps[..1], 0, mid + Duration::from_millis(60));
        assert!(shrunk[1].right < grown[1].right && shrunk[1].right > initial[1].right);
        assert_eq!(
            dock.frame(&apps[..1], 0, mid + Duration::from_millis(250)),
            (initial, false)
        );
    }

    #[test]
    fn every_app_has_a_slot() {
        let apps: Vec<_> = (1..=100).map(|id| Action::Window(HWND(id as _))).collect();
        for (width, height) in [(1920, 48), (1080, 84), (800, 96)] {
            let mut seen = Vec::new();
            for page in 0..apps.len() {
                let items = layout(width, height, &apps, page, Items::default(), None);
                assert_eq!(
                    islands(&items, height),
                    islands(
                        &layout(width, height, &apps, 0, Items::default(), None),
                        height
                    )
                );
                assert!(items.windows(2).all(|pair| pair[0].right <= pair[1].left));
                assert!(items.last().unwrap().right <= width);
                for item in items {
                    if let Action::Window(hwnd) = item.action {
                        seen.push(Action::Window(hwnd))
                    }
                }
                if seen.len() >= apps.len() {
                    break;
                }
            }
            assert_eq!(seen, apps);
        }
    }
}
