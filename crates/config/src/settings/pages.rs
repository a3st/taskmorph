//! What the settings window shows.

use super::canvas::{Align, Font, Rect, Rgba};
use super::ui::{self, Key, format_number, hsv_to_rgb, rgb_to_hsv};
use super::{Settings, main_window};
use crate::config::*;
use crate::dwm;
use crate::i18n::{keys as k, tr};

use windows::core::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Layout,
    Appearance,
    Behavior,
}

const PAGES: [(Page, &str, char); 3] = [
    (Page::Layout, k::LAYOUT, '\u{e90e}'),
    (Page::Appearance, k::APPEARANCE, '\u{e790}'),
    (Page::Behavior, k::BEHAVIOR, '\u{e713}'),
];

const NAV_WIDE: f32 = 200.0;
const NAV_NARROW: f32 = 56.0;
/// Pages do not get wider than this.
const MAX_PAGE: f32 = 860.0;
/// Narrower cards put their control below the text.
const STACK_BELOW: f32 = 560.0;
const PAD: f32 = 16.0;
const GAP: f32 = 4.0;

/// Ready-made colors, 0xRRGGBB.
const SAMPLES: [u32; 12] = [
    0x000000, 0x1c1c1c, 0x4a5459, 0xeeeeee, 0x0078d4, 0x0099bc, 0x107c10, 0x8764b8, 0xe3008c,
    0xe81123, 0xf7630c, 0xffb900,
];


fn string_value(s: &str) -> Input {
    Input::String(s.to_owned())
}

/// "#RRGGBB", or "#RRGGBBAA" if it is not opaque.
fn hex(color: u32) -> String {
    if color & 0xff == 0xff {
        format!("#{:06X}", color >> 8)
    } else {
        format!("#{color:08X}")
    }
}

fn straight([r, g, b, a]: [u8; 4]) -> Rgba {
    [r, g, b, a].map(|c| f32::from(c) / 255.0)
}

/// Places cards from top to bottom.
struct Column {
    x: f32,
    w: f32,
    y: f32,
}

impl Column {
    fn take(&mut self, h: f32, gap: f32) -> Rect {
        let r = Rect::new(self.x, self.y, self.w, h);
        self.y += h + gap;
        r
    }
}

impl Settings {
    /// Draws the window and handles the input since the last time.
    pub fn frame(&mut self) -> Result<()> {
        let (w, h) = self.ui.canvas.begin()?;
        self.ui.begin();
        let window = Rect::new(0.0, 0.0, w, h);
        self.ui.view = window;
        self.ui.blocked = self.confirm_reset;

        let nav = if w >= 720.0 { NAV_WIDE } else { NAV_NARROW };
        self.navigation(nav);
        self.ui.canvas.text(
            concat!("v", env!("CARGO_PKG_VERSION")),
            Rect::new(8., h - 52., nav - 16., 40.),
            Font::Caption,
            Align::Center,
            self.ui.colors.dim,
        );

        let view = Rect {
            l: nav,
            b: window.b - 64.,
            ..window
        };
        self.scroll_page(view);
        self.ui.view = view;
        self.ui.canvas.clip(view);
        let width = (view.w() - 48.0).min(MAX_PAGE);
        let mut c = Column {
            x: view.l + (view.w() - width) / 2.0,
            w: width,
            y: 12.0 - self.scroll,
        };
        let title = PAGES
            .iter()
            .find(|p| p.0 == self.page)
            .map_or("", |p| tr(p.1));
        let r = c.take(44.0, 8.0);
        let ink = self.ui.colors.text;
        self.ui.canvas.text(title, r, Font::Title, Align::Left, ink);
        self.messages(&mut c);
        match self.page {
            Page::Layout => self.layout_page(&mut c),
            Page::Appearance => self.appearance_page(&mut c),
            Page::Behavior => self.behavior_page(&mut c),
        }
        self.page_height = c.y + self.scroll + 20.0;
        self.ui.canvas.unclip();
        self.scrollbar(view);

        self.ui.view = window;
        let footer = Rect::new(nav, view.b, w - nav, 64.);
        self.ui.canvas.fill(footer, 0., self.ui.colors.solid);
        let button = Rect::new(w - 136., view.b + 12., 112., 40.);
        if self.ui.button("apply settings", button, tr(k::APPLY), true) {
            self.apply();
        }
        let reset = Rect::new(button.l - 144., view.b + 12., 134., 40.);
        if self.ui.button("reset", reset, tr(k::DEFAULTS), false) {
            self.confirm_reset = true;
            self.ui.animating = true;
        }
        let dirty = self.reset_pending
            || !self.unsaved.is_empty()
            || self.starts_with_windows != self.initial_startup;
        let label = if dirty { tr(k::DIRTY) } else { "" };
        self.ui.canvas.text(
            label,
            Rect::new(nav + 16., view.b + 12., (reset.l - nav - 22.).max(0.), 40.),
            Font::Body,
            Align::Left,
            self.ui.colors.dim,
        );
        self.show_notice(view);

        self.ui.view = window;
        if self.confirm_reset {
            self.reset_dialog(window);
        }
        self.ui.draw_tip(window);
        if !self.ui.canvas.end() {
            self.ui.animating = true;
        }
        if let Some(r) = self.ui.end()
            && !self.confirm_reset
            && r.l >= view.l
        {
            // Keep the control that has the focus in view.
            let by = if r.b > view.b - 24.0 {
                r.b - view.b + 60.0
            } else {
                (r.t - 60.0).min(0.0)
            };
            self.scroll_to(self.scroll + by, view);
        }
        Ok(())
    }

    fn scroll_to(&mut self, to: f32, view: Rect) {
        let goal = to.clamp(0.0, (self.page_height - view.h()).max(0.0));
        self.ui.scroll_goal = goal;
        self.ui.animating |= goal != self.scroll;
    }

    fn scroll_page(&mut self, view: Rect) {
        let ui = &self.ui;
        let mut to = ui.scroll_goal;
        if !ui.blocked {
            to -= ui.input.wheel * 90.0;
            if !ui.is_editing() {
                let page = view.h() * 0.8;
                for (key, by) in [
                    (Key::PageUp, -page),
                    (Key::PageDown, page),
                    (Key::Home, -1e6),
                    (Key::End, 1e6),
                ] {
                    to += if ui.has_key(key) { by } else { 0.0 };
                }
            }
        }
        // Also corrects the position after the page or the window got smaller.
        self.scroll_to(to, view);
        self.scroll = self.ui.ease(ui::id("scroll"), self.ui.scroll_goal);
    }

    fn scrollbar(&mut self, view: Rect) {
        let range = self.page_height - view.h();
        if range <= 0.0 {
            return;
        }
        let track = Rect::new(view.r - 14.0, view.t + 4.0, 14.0, view.h() - 8.0);
        let len = (track.h() * view.h() / self.page_height).max(30.0);
        self.ui.view = track;
        let t = self.ui.drag(ui::id("scrollbar"), track);
        if t.held {
            let at = (self.ui.input.mouse.1 - track.t - len / 2.0) / (track.h() - len);
            self.scroll_to(at * range, view);
        }
        let wide = self.ui.ease(
            ui::id("scrollbar"),
            if t.hover || t.held { 6.0 } else { 2.0 },
        );
        let top = track.t + (track.h() - len) * (self.scroll / range).clamp(0.0, 1.0);
        let thumb = Rect::new(view.r - 5.0 - wide, top, wide, len);
        self.ui
            .canvas
            .fill(thumb, wide / 2.0, self.ui.colors.outline);
    }

    fn navigation(&mut self, width: f32) {
        let c = self.ui.colors;
        let index = PAGES
            .iter()
            .position(|p| p.0 == self.page)
            .unwrap_or_default();
        let top = self
            .ui
            .ease(ui::id("navigation selection"), 12.0 + 40.0 * index as f32);
        let selected = Rect::new(8.0, top, width - 16.0, 36.0);
        self.ui.canvas.fill(selected, 4.0, c.hover);
        self.ui
            .canvas
            .fill(Rect::new(selected.l, top + 10., 3., 16.), 1.5, c.accent);
        for (i, (page, key, glyph)) in PAGES.into_iter().enumerate() {
            let label = tr(key);
            let r = Rect::new(8.0, 12.0 + 40.0 * i as f32, width - 16.0, 36.0);
            let (t, glow) = self.ui.area(key, r, 4.0);
            let chosen = self.page == page;
            if !chosen {
                let [red, green, blue, a] = c.hover;
                self.ui
                    .canvas
                    .fill(r, 4., [red, green, blue, a * 0.55 * glow]);
            }
            self.ui
                .canvas
                .icon(glyph, Rect { r: r.l + 40.0, ..r }, c.text);
            if width == NAV_WIDE {
                self.ui.canvas.text(
                    label,
                    Rect { l: r.l + 44.0, ..r },
                    Font::Body,
                    Align::Left,
                    c.text,
                );
            } else {
                self.ui.tip(label, r, label);
            }
            if t.clicked && !chosen {
                self.page = page;
                self.ui.scroll_goal = 0.0;
                self.ui.jump(ui::id("scroll"), 0.0);
                self.ui.animating = true;
            }
        }
    }

    // ---------- building blocks

    fn panel(&mut self, c: &mut Column, h: f32) -> Rect {
        let r = c.take(h, GAP);
        self.ui.canvas.fill(r, 6.0, self.ui.colors.card);
        self.ui.canvas.stroke(r, 6.0, 1.0, self.ui.colors.line);
        r
    }

    fn heading(&mut self, c: &mut Column, text: &str) {
        c.y += 14.0;
        let r = c.take(24.0, 4.0);
        self.ui
            .canvas
            .text(text, r, Font::Strong, Align::Left, self.ui.colors.text);
    }

    /// A card with a title, a note and `more` free space below. Returns the place for its control,
    /// which is `control` wide if there is room, and the free space.
    fn card(
        &mut self,
        c: &mut Column,
        title: &str,
        note: &str,
        control: f32,
        more: f32,
    ) -> (Rect, Rect) {
        let stacked = c.w < STACK_BELOW && control > 100.0;
        let inner = c.w - 2.0 * PAD;
        let text_w = if stacked || control == 0.0 {
            inner
        } else {
            inner - control - PAD
        };
        let note_h = if note.is_empty() {
            0.0
        } else {
            self.ui.canvas.measure(note, Font::Caption, text_w).1
        };
        let text_h = 20.0 + note_h;
        let head = if stacked {
            text_h + 24.0 + 40.0
        } else {
            (text_h + 24.0).max(60.0)
        };
        let r = self.panel(c, head + more);
        let top = if stacked {
            r.t + 12.0
        } else {
            r.t + (head - text_h) / 2.0
        };
        let colors = self.ui.colors;
        self.ui.canvas.text(
            title,
            Rect::new(r.l + PAD, top, text_w, 20.0),
            Font::Body,
            Align::Left,
            colors.text,
        );
        let below = Rect::new(r.l + PAD, top + 20.0, text_w, note_h);
        self.ui
            .canvas
            .paragraph(note, below, Font::Caption, colors.dim);
        let place = if stacked {
            Rect::new(r.l + PAD, r.t + text_h + 18.0, inner, 40.0)
        } else {
            Rect::new(r.r - PAD - control, r.t, control, head)
        };
        (
            place,
            Rect {
                l: r.l + PAD,
                t: r.t + head,
                r: r.r - PAD,
                b: r.b,
            },
        )
    }

    fn switch(&mut self, c: &mut Column, title: &str, note: &str, on: bool) -> bool {
        let (r, _) = self.card(c, title, note, 90.0, 0.0);
        self.ui.toggle(title, r, on, true)
    }

    fn pick(
        &mut self,
        c: &mut Column,
        title: &str,
        note: &str,
        options: &[&str],
        chosen: usize,
    ) -> Option<usize> {
        let (r, _) = self.card(c, title, note, 100.0 * options.len() as f32, 0.0);
        self.ui.choice(title, r, options, chosen)
    }

    fn set_look(&mut self, path: &[&'static str], value: Input) {
        self.set(path.to_vec(), value);
    }

    // ---------- pages

    /// One line that needs attention, with an optional button. Returns whether it was clicked.
    fn message(
        &mut self,
        c: &mut Column,
        mark: Rgba,
        glyph: char,
        text: &str,
        button: &str,
    ) -> bool {
        let button_w = if button.is_empty() { 0.0 } else { 150.0 };
        let text_w = c.w - 60.0 - button_w;
        let h = self.ui.canvas.measure(text, Font::Body, text_w).1 + 24.0;
        let r = self.panel(c, h.max(48.0));
        let [red, green, blue, _] = mark;
        self.ui.canvas.fill(r, 6.0, [red, green, blue, 0.16]);
        self.ui
            .canvas
            .icon(glyph, Rect { r: r.l + 44.0, ..r }, mark);
        let ink = self.ui.colors.text;
        self.ui.canvas.paragraph(
            text,
            Rect::new(r.l + 44.0, r.t, text_w, r.h()),
            Font::Body,
            ink,
        );
        !button.is_empty()
            && self
                .ui
                .button(text, r.inset(8.0).right(button_w - 16.0), button, false)
    }

    /// Floats at the bottom, where it is seen however far the page is scrolled.
    fn show_notice(&mut self, view: Rect) {
        let up = self.ui.ease(
            ui::id("notice"),
            if self.notice.is_some() { 1.0 } else { 0.0 },
        );
        let Some(text) = self.notice.clone() else {
            return;
        };
        let (w, h) = self.ui.canvas.measure(&text, Font::Body, view.w() - 100.0);
        let (w, h) = (w.ceil() + 60.0, h + 24.0);
        let r = Rect::new(view.center().0 - w / 2.0, view.b - (h + 20.0) * up, w, h);
        let c = self.ui.colors;
        self.ui.canvas.fill(r, 8.0, c.solid);
        self.ui
            .canvas
            .stroke(r, 8.0, 1.0, [c.outline[0], c.outline[1], c.outline[2], 0.3]);
        self.ui
            .canvas
            .icon('\u{e946}', Rect { r: r.l + 44.0, ..r }, c.accent);
        self.ui
            .canvas
            .paragraph(&text, Rect { l: r.l + 44.0, ..r }, Font::Body, c.text);
    }

    fn messages(&mut self, c: &mut Column) {
        let bad = if self.ui.colors.dark {
            [1.0, 0.6, 0.64, 1.0]
        } else {
            [0.77, 0.17, 0.11, 1.0]
        };
        let accent = self.ui.colors.accent;
        if let Some(e) = self.error.clone() {
            self.message(c, bad, '\u{e783}', &e, "");
        }
        if main_window().is_none() {
            self.message(c, accent, '\u{e946}', tr(k::OFFLINE), "");
        }
    }

    fn layout_page(&mut self, c: &mut Column) {
        self.heading(c, tr(k::SHAPE));
        self.modes(c);
    }

    /// Three tiles that show what each mode looks like.
    fn modes(&mut self, c: &mut Column) {
        let current = self.cfg.primary.mode;
        let tiles = [
            (Mode::Compact, tr(k::COMPACT), tr(k::COMPACT_HINT)),
            (Mode::Split, tr(k::SPLIT), tr(k::SPLIT_HINT)),
            (Mode::FullWidth, tr(k::FULL), tr(k::FULL_HINT)),
        ];
        let small = c.w < STACK_BELOW;
        let r = self.panel(c, if small { 124.0 } else { 142.0 });
        let w = (r.w() - 2.0 * PAD - 24.0) / 3.0;
        let colors = self.ui.colors;
        for (i, (mode, label, note)) in tiles.into_iter().enumerate() {
            let tile = Rect::new(
                r.l + PAD + (w + 12.0) * i as f32,
                r.t + PAD,
                w,
                r.h() - 2.0 * PAD,
            );
            let (t, glow) = self.ui.area(label, tile, 6.0);
            self.ui.tip(label, tile, note);
            let screen = Rect {
                b: tile.t + 66.0,
                ..tile
            };
            self.ui.canvas.fill(
                screen,
                6.0,
                if colors.dark {
                    [0.0, 0.0, 0.0, 0.3]
                } else {
                    [0.0, 0.0, 0.0, 0.08]
                },
            );
            let chosen = mode == current;
            let [cr, cg, cb, _] = colors.outline;
            let line = if chosen {
                colors.accent
            } else {
                [cr, cg, cb, 0.25 + 0.4 * glow]
            };
            self.ui
                .canvas
                .stroke(screen, 6.0, if chosen { 2.0 } else { 1.0 }, line);
            let bar = Rect {
                t: screen.b - 20.0,
                b: screen.b - 6.0,
                ..screen
            };
            let part = |from: f32, to: f32| Rect {
                l: bar.l + bar.w() * from,
                r: bar.l + bar.w() * to,
                ..bar
            };
            let (bars, icons, tray): (Vec<Rect>, f32, f32) = match mode {
                Mode::Compact => (vec![part(0.24, 0.76)], 0.29, 0.62),
                Mode::Split => (vec![part(0.29, 0.6), part(0.76, 0.96)], 0.34, 0.8),
                Mode::FullWidth => (vec![part(0.04, 0.96)], 0.34, 0.82),
            };
            for b in bars {
                self.ui.canvas.fill(b, 5.0, colors.outline);
            }
            let dot = if colors.dark {
                [0.0, 0.0, 0.0, 0.7]
            } else {
                [1.0, 1.0, 1.0, 0.9]
            };
            for k in 0..4 {
                let at = part(icons + 0.06 * k as f32, 1.0);
                self.ui
                    .canvas
                    .circle((at.l + 3.0, bar.center().1), 2.5, dot);
            }
            self.ui.canvas.fill(
                Rect {
                    t: bar.t + 5.0,
                    b: bar.b - 5.0,
                    ..part(tray, tray + 0.1)
                },
                2.0,
                dot,
            );
            let name = Rect {
                t: screen.b + 4.0,
                b: screen.b + 24.0,
                ..tile
            };
            self.ui.canvas.text(
                label,
                name,
                if small { Font::Caption } else { Font::Body },
                Align::Center,
                colors.text,
            );
            if !small {
                self.ui.canvas.text(
                    note,
                    Rect {
                        t: name.b,
                        b: name.b + 18.0,
                        ..tile
                    },
                    Font::Caption,
                    Align::Center,
                    colors.dim,
                );
            }
            if t.clicked && !chosen {
                self.set_look(
                    &["mode"],
                    string_value(if mode == Mode::FullWidth {
                        "full_width"
                    } else {
                        "content_fit"
                    }),
                );
                if mode != Mode::FullWidth {
                    self.set_look(
                        &["content_fit", "layout"],
                        string_value(if mode == Mode::Split {
                            "split"
                        } else {
                            "compact"
                        }),
                    );
                }
            }
        }
    }

    fn appearance_page(&mut self, c: &mut Column) {
        self.heading(c, tr(k::BACKGROUND));
        let v = self.cfg.primary;
        let styles = [
            (Style::Auto, "auto"),
            (Style::Acrylic, "acrylic"),
            (Style::Solid, "solid"),
            (Style::None, "none"),
        ];
        let chosen = styles.iter().position(|s| s.0 == v.style).unwrap_or(0);
        let note = tr(k::STYLE_HINT);
        if let Some(i) = self.pick(
            c,
            tr(k::STYLE),
            note,
            &[tr(k::AUTO), tr(k::ACRYLIC), tr(k::SOLID), tr(k::NONE)],
            chosen,
        ) {
            self.set_look(&["background", "style"], string_value(styles[i].1));
        }
        if v.style != Style::None {
            let note = tr(k::BG_HINT);
            self.color(
                c,
                tr(k::BG_COLOR),
                note,
                &["background", "color"],
                v.color,
                false,
            );
            self.opacity(c, &v);
        }

        self.heading(c, tr(k::BORDER));

        if v.border_width > 0.0 {
            let note = tr(k::BORDER_HINT);
            self.color(
                c,
                tr(k::BORDER_COLOR),
                note,
                &["border", "color"],
                v.border_color,
                true,
            );
        }
    }

    fn opacity(&mut self, c: &mut Column, v: &Look) {
        let custom = v.opacity.is_some();
        let shown = f32::from(dwm::paint(v, &self.theme).fill[3]) / 255.0;
        let percent = (v.opacity.unwrap_or(shown) * 100.0).round();
        let note = tr(k::OPACITY_HINT).replace("{percent}", &percent.to_string());
        let (r, body) = self.card(
            c,
            tr(k::OPACITY),
            &note,
            200.0,
            if custom { 48.0 } else { 0.0 },
        );
        let write = |p: f32| Input::Number(format_number(p / 100.0));
        if let Some(i) = self.ui.choice(
            tr(k::OPACITY),
            r,
            &[tr(k::AUTO), tr(k::CUSTOM)],
            usize::from(custom),
        ) {
            self.set_look(
                &["background", "opacity"],
                if i == 0 {
                    string_value("auto")
                } else {
                    write(percent)
                },
            );
        }
        if custom
            && let Some(p) = self.ui.number(
                tr(k::OPACITY_VALUE),
                Rect {
                    b: body.t + 40.0,
                    ..body
                },
                percent,
                100.0,
                100.0,
            )
        {
            self.set_look(&["background", "opacity"], write(p));
        }
    }

    fn color(
        &mut self,
        c: &mut Column,
        title: &str,
        note: &str,
        path: &[&'static str],
        value: Color,
        with_alpha: bool,
    ) {
        let custom = if let Color::Rgba(v) = value {
            Some(v)
        } else {
            None
        };
        let beside = c.w >= STACK_BELOW;
        let more = match (custom, beside) {
            (None, _) => 0.0,
            (_, true) => 212.0,
            _ if with_alpha => 384.0,
            _ => 344.0,
        };
        let (r, body) = self.card(c, title, note, 300.0, more);
        let chosen = match value {
            Color::Auto => 0,
            Color::Accent => 1,
            Color::Rgba(_) => 2,
        };
        if let Some(i) = self.ui.choice(
            title,
            r,
            &[tr(k::AUTO), tr(k::ACCENT), tr(k::CUSTOM)],
            chosen,
        ) {
            let start = dwm::paint(&self.cfg.primary, &self.theme);
            let [r, g, b, a] = if with_alpha { start.border } else { start.fill };
            let start = u32::from_be_bytes([r, g, b, if with_alpha { a } else { 255 }]);
            self.set_look(
                path,
                string_value(&["auto".into(), "accent".into(), hex(start)][i]),
            );
        }
        let Some(color) = custom else { return };

        let field = Rect::new(body.l, body.t, if beside { 300.0 } else { body.w() }, 200.0);
        let hsv = match self.hsv {
            Some((c, hsv)) if c == color >> 8 => hsv,
            _ => {
                let [r, g, b, _] = straight(color.to_be_bytes());
                rgb_to_hsv([r, g, b])
            }
        };
        let name = |part: &str| format!("{title} {part}");
        let mut new = None;
        if let Some(hsv) = self.ui.color_field(&name("field"), field, hsv) {
            let [r, g, b] = hsv_to_rgb(hsv).map(|c| (c * 255.0).round() as u8);
            let rgb = u32::from_be_bytes([0, r, g, b]);
            self.hsv = Some((rgb, hsv));
            new = Some(rgb << 8 | color & 0xff);
        }

        let mut side = if beside {
            Rect {
                l: field.r + 24.0,
                ..body
            }
        } else {
            Rect {
                t: field.b + 4.0,
                ..body
            }
        };
        let line = Rect {
            b: side.t + 36.0,
            ..side
        };
        self.ui.canvas.fill(
            Rect::new(line.l, line.t + 2.0, 32.0, 32.0),
            4.0,
            straight(color.to_be_bytes()),
        );
        self.ui.canvas.stroke(
            Rect::new(line.l, line.t + 2.0, 32.0, 32.0),
            4.0,
            1.0,
            self.ui.colors.outline,
        );
        let entry = Rect::new(line.l + 44.0, line.t, 120.0, 36.0);
        self.ui.tip(title, entry, tr(k::HEX_HINT));
        let typed = self.ui.text_box(&name("hex"), entry, &hex(color), |c| {
            c.is_ascii_hexdigit() || c == '#'
        });
        if let Some(text) = typed
            && let Some(v) = parse_hex(&format!("#{}", text.trim_start_matches('#')))
        {
            new = Some(v);
        }
        side.t += 48.0;
        for (i, rgb) in SAMPLES.into_iter().enumerate() {
            let at = (
                side.l + 15.0 + 36.0 * (i % 6) as f32,
                side.t + 15.0 + 36.0 * (i / 6) as f32,
            );
            let paint = straight((rgb << 8 | 0xff).to_be_bytes());
            if self
                .ui
                .sample(&name(&i.to_string()), at, paint, rgb == color >> 8)
            {
                new = Some(rgb << 8 | color & 0xff);
            }
        }
        side.t += 76.0;
        if with_alpha {
            let r = Rect {
                b: side.t + 40.0,
                ..side
            };
            self.ui
                .canvas
                .text(tr(k::ALPHA), r, Font::Body, Align::Left, self.ui.colors.dim);
            let percent = ((color & 0xff) as f32 / 2.55).round();
            let place = Rect { l: r.l + 80.0, ..r };
            if let Some(p) = self.ui.number(&name("alpha"), place, percent, 100.0, 100.0) {
                new = Some(color & !0xff | (p * 2.55).round() as u32);
            }
        }
        if let Some(new) = new.filter(|n| *n != color) {
            self.set_look(path, string_value(&hex(new)));
        }
    }

    fn behavior_page(&mut self, c: &mut Column) {
        self.heading(c, tr(k::GENERAL));
        let languages = ["system", "ru-RU", "en-US"];
        let current = languages
            .iter()
            .position(|s| *s == self.cfg.language)
            .unwrap_or_default();
        if let Some(i) = self.pick(
            c,
            tr(k::LANGUAGE),
            "",
            &[tr(k::SYSTEM_LANG), tr(k::RUSSIAN), tr(k::ENGLISH)],
            current,
        ) {
            self.set(vec!["language"], string_value(languages[i]));
        }
        let on = self.starts_with_windows;
        if self.switch(c, tr(k::STARTUP), tr(k::STARTUP_HINT), on) {
            self.starts_with_windows = !on;
            self.ui.animating = true;
        }
        let admin = self.cfg.run_admin;
        if self.switch(c, tr(k::ADMIN), tr(k::ADMIN_HINT), admin) {
            self.set(vec!["run_admin"], Input::Bool(!admin));
        }
    }

    fn reset_dialog(&mut self, window: Rect) {
        let c = self.ui.colors;
        self.ui.canvas.fill(window, 0.0, [0.0, 0.0, 0.0, 0.35]);
        let w = (window.w() - 32.0).min(420.0);
        let (x, y) = window.center();
        let r = Rect::new(x - w / 2.0, y - 90.0, w, 180.0);
        self.ui.canvas.fill(r, 8.0, c.solid);
        let foot = Rect { t: r.b - 72.0, ..r };
        self.ui
            .canvas
            .stroke(r, 8.0, 1.0, [c.outline[0], c.outline[1], c.outline[2], 0.3]);
        let line = Rect::new(r.l + 24.0, r.t + 18.0, w - 48.0, 28.0);
        self.ui
            .canvas
            .text(tr(k::CONFIRM), line, Font::Strong, Align::Left, c.text);
        let text = tr(k::CONFIRM_HINT);
        let body = Rect {
            t: line.b,
            b: foot.t - 4.0,
            ..line
        };
        self.ui.canvas.paragraph(text, body, Font::Body, c.dim);
        // The page behind was drawn as blocked; only the dialog reacts.
        self.ui.blocked = false;
        let half = (w - 48.0 - 8.0) / 2.0;
        let yes = self.ui.button(
            "dialog yes",
            Rect::new(r.l + 24.0, foot.t, half, 72.0),
            tr(k::RESET),
            true,
        );
        let no = self.ui.button(
            "dialog no",
            Rect::new(r.l + 32.0 + half, foot.t, half, 72.0),
            tr(k::CANCEL),
            false,
        );
        if yes {
            self.reset();
        }
        if yes || no || self.ui.has_key(Key::Escape) {
            self.confirm_reset = false;
            self.ui.animating = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_are_written_as_they_are_read() {
        for c in [0x0078d4ff, 0x11223344, 0x000000ff, 0xffffff00] {
            assert_eq!(parse_hex(&hex(c)), Some(c));
        }
    }

    #[test]
    fn admin_is_opt_in() {
        assert!(!parse(DEFAULT_TEXT).unwrap().run_admin);
        let text = crate::config::set(
            DEFAULT_TEXT,
            &["run_admin"],
            &crate::config::Input::Bool(true),
        )
        .unwrap();
        assert!(parse(&text).unwrap().run_admin);
    }
}
