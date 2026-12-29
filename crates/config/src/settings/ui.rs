//! A small immediate-mode toolkit with the controls of the Windows 11 settings app.
//!
//! Every frame runs the page code once. It draws the controls, handles the input that belongs
//! to them, and returns what the user changed.

use super::canvas::{Align, Canvas, Font, Rect, Rgba};
use std::collections::HashMap;
use std::time::Instant;

pub type Id = u64;

/// How long the mouse has to rest before an explanation shows.
const TIP_MS: u128 = 500;

/// Stable name of a control.
pub fn id(name: &str) -> Id {
    name.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Tab { back: bool },
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Enter,
    Space,
    Escape,
    Backspace,
    Delete,
    SelectAll,
    PageUp,
    PageDown,
}

/// What happened since the last frame.
#[derive(Default)]
pub struct Input {
    pub mouse: (f32, f32),
    pub pressed: bool,
    pub released: bool,
    pub wheel: f32,
    pub keys: Vec<Key>,
    pub typed: String,
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub text: Rgba,
    pub dim: Rgba,
    pub card: Rgba,
    pub line: Rgba,
    pub control: Rgba,
    pub hover: Rgba,
    /// Strong outline of empty controls.
    pub outline: Rgba,
    pub accent: Rgba,
    pub on_accent: Rgba,
    /// Opaque surface for dialogs.
    pub solid: Rgba,
    pub thumb: Rgba,
}

impl Palette {
    pub fn new(dark: bool, accent: [u8; 3]) -> Self {
        let [r, g, b] = accent.map(|c| f32::from(c) / 255.0);
        let gray = |v: f32, a: f32| [v, v, v, a];
        if dark {
            Self {
                dark,
                text: gray(1.0, 1.0),
                dim: gray(1.0, 0.77),
                card: gray(1.0, 0.05),
                line: gray(0.0, 0.18),
                control: gray(1.0, 0.06),
                hover: gray(1.0, 0.09),
                outline: gray(1.0, 0.55),
                accent: [r, g, b, 1.0],
                on_accent: gray(0.0, 1.0),
                solid: gray(0.17, 1.0),
                thumb: gray(0.27, 1.0),
            }
        } else {
            Self {
                dark,
                text: gray(0.0, 0.9),
                dim: gray(0.0, 0.62),
                card: gray(1.0, 0.7),
                line: gray(0.0, 0.07),
                control: gray(1.0, 0.75),
                hover: gray(0.0, 0.04),
                outline: gray(0.0, 0.45),
                accent: [r, g, b, 1.0],
                on_accent: gray(1.0, 1.0),
                solid: gray(0.98, 1.0),
                thumb: gray(1.0, 1.0),
            }
        }
    }
}

fn fade([r, g, b, a]: Rgba, by: f32) -> Rgba {
    [r, g, b, a * by]
}

/// Text that is being typed into a box.
struct Edit {
    id: Id,
    text: String,
    /// In characters.
    caret: usize,
    all_selected: bool,
}

impl Edit {
    fn split(&self) -> (String, String) {
        (
            self.text.chars().take(self.caret).collect(),
            self.text.chars().skip(self.caret).collect(),
        )
    }

    fn insert(&mut self, new: &str) {
        self.clear_selection();
        let (before, after) = self.split();
        self.caret += new.chars().count();
        self.text = before + new + &after;
    }

    fn clear_selection(&mut self) -> bool {
        let had = std::mem::take(&mut self.all_selected);
        if had {
            self.text.clear();
            self.caret = 0;
        }
        had
    }

    fn key(&mut self, key: Key) {
        let len = self.text.chars().count();
        match key {
            Key::Backspace | Key::Delete if self.clear_selection() => {}
            Key::Backspace if self.caret > 0 => {
                let (mut before, after) = self.split();
                before.pop();
                self.text = before + &after;
                self.caret -= 1;
            }
            Key::Delete => {
                let (before, after) = self.split();
                self.text = before
                    + after
                        .get(after.chars().next().map_or(0, char::len_utf8)..)
                        .unwrap_or("");
            }
            Key::Left => self.caret = self.caret.saturating_sub(1),
            Key::Right => self.caret = (self.caret + 1).min(len),
            Key::Home => self.caret = 0,
            Key::End => self.caret = len,
            _ => {}
        }
        self.all_selected = key == Key::SelectAll;
    }
}

/// How the pointer and keyboard relate to one control right now.
#[derive(Default, Clone, Copy)]
pub struct Touch {
    pub hover: bool,
    /// The mouse went down on it and is still down.
    pub held: bool,
    pub clicked: bool,
    pub focused: bool,
}

pub struct Ui {
    pub canvas: Canvas,
    pub input: Input,
    pub colors: Palette,
    /// Set while a dialog covers the page.
    pub blocked: bool,
    /// The visible part of the page.
    pub view: Rect,
    pub animating: bool,
    pub scroll_goal: f32,
    /// Explanation for what the mouse rests on: its name, place, text, and since when.
    tip: Option<(Id, Rect, String, Instant)>,
    tip_seen: bool,
    active: Option<Id>,
    focus: Option<Id>,
    /// The focus was moved with the keyboard, so show it.
    ring: bool,
    order: Vec<(Id, Rect)>,
    motion: HashMap<Id, f32>,
    edit: Option<Edit>,
    last_frame: Instant,
    step: f32,
}

impl Ui {
    pub fn new(canvas: Canvas, colors: Palette) -> Self {
        Self {
            canvas,
            input: Input::default(),
            colors,
            blocked: false,
            view: Rect::default(),
            animating: false,
            scroll_goal: 0.0,
            tip: None,
            tip_seen: false,
            active: None,
            focus: None,
            ring: false,
            order: Vec::new(),
            motion: HashMap::new(),
            edit: None,
            last_frame: Instant::now(),
            step: 0.0,
        }
    }

    pub fn begin(&mut self) {
        let now = Instant::now();
        // After a pause the first step of an animation must not jump to its end.
        self.step = now.duration_since(self.last_frame).as_secs_f32().min(0.03);
        self.last_frame = now;
        self.animating = false;
        self.tip_seen = false;
        self.order.clear();
        if self.input.pressed {
            self.focus = None;
            self.ring = false;
        }
    }

    /// Moves the focus with Tab and forgets the input. Returns a control to scroll to.
    pub fn end(&mut self) -> Option<Rect> {
        let mut target = None;
        for key in std::mem::take(&mut self.input.keys) {
            if let Key::Tab { back } = key
                && !self.order.is_empty()
            {
                let n = self.order.len();
                let at = self.order.iter().position(|(i, _)| Some(*i) == self.focus);
                let next = match at {
                    Some(i) => (i + if back { n - 1 } else { 1 }) % n,
                    None if back => n - 1,
                    None => 0,
                };
                (self.focus, self.ring, self.animating) = (Some(self.order[next].0), true, true);
                target = Some(self.order[next].1);
            }
        }
        if self.input.released {
            self.active = None;
        }
        self.input = Input {
            mouse: self.input.mouse,
            ..Input::default()
        };
        target
    }

    pub fn is_editing(&self) -> bool {
        self.edit.is_some()
    }

    pub fn has_key(&self, key: Key) -> bool {
        self.input.keys.contains(&key)
    }

    fn focused_key(&self, id: Id, key: Key) -> bool {
        !self.blocked && self.focus == Some(id) && self.has_key(key)
    }

    /// Follows `goal` smoothly.
    pub fn ease(&mut self, id: Id, goal: f32) -> f32 {
        let step = (self.step * 16.0).min(1.0);
        let v = self.motion.entry(id).or_insert(goal);
        *v += (goal - *v) * step;
        if (goal - *v).abs() < 0.01 {
            *v = goal;
        } else {
            self.animating = true;
        }
        *v
    }

    /// Goes to `value` without easing.
    pub fn jump(&mut self, id: Id, value: f32) {
        self.motion.insert(id, value);
    }

    /// Explains `r` when the mouse rests on it.
    pub fn tip(&mut self, name: &str, r: Rect, text: &str) {
        let over = r.contains(self.input.mouse) && self.view.contains(self.input.mouse);
        if self.blocked || !over || self.active.is_some() {
            return;
        }
        self.tip_seen = true;
        let id = id(name);
        match &mut self.tip {
            Some((i, at, ..)) if *i == id => *at = r,
            _ => self.tip = Some((id, r, text.into(), Instant::now())),
        }
    }

    pub fn draw_tip(&mut self, window: Rect) {
        if !self.tip_seen {
            self.tip = None;
        }
        let Some((_, at, text, since)) = self.tip.clone() else {
            return;
        };
        if since.elapsed().as_millis() < TIP_MS {
            self.animating = true;
            return;
        }
        let (w, h) = self.canvas.measure(&text, Font::Caption, 280.0);
        let (w, h) = (w.ceil() + 18.0, h + 12.0);
        let x = (at.center().0 - w / 2.0).min(window.r - w - 4.0).max(4.0);
        let y = if at.t - h - 6.0 >= 0.0 {
            at.t - h - 6.0
        } else {
            at.b + 6.0
        };
        let r = Rect::new(x, y, w, h);
        self.canvas.fill(r, 4.0, self.colors.solid);
        self.canvas
            .stroke(r, 4.0, 1.0, fade(self.colors.outline, 0.3));
        self.canvas.paragraph(
            &text,
            Rect { l: r.l + 9.0, ..r },
            Font::Caption,
            self.colors.text,
        );
    }

    /// For something that only the mouse uses.
    pub fn drag(&mut self, id: Id, r: Rect) -> Touch {
        let t = self.touch(id, r);
        self.order.pop_if(|(i, _)| *i == id);
        t
    }

    pub fn touch(&mut self, id: Id, r: Rect) -> Touch {
        if self.blocked {
            return Touch::default();
        }
        self.order.push((id, r));
        let over = r.contains(self.input.mouse) && self.view.contains(self.input.mouse);
        if over && self.input.pressed && self.active.is_none() {
            (self.active, self.focus) = (Some(id), Some(id));
        }
        let held = self.active == Some(id);
        let focused = self.focus == Some(id);
        let by_key = focused && (self.has_key(Key::Space) || self.has_key(Key::Enter));
        Touch {
            hover: over && (held || self.active.is_none()),
            held,
            clicked: (held && over && self.input.released) || by_key,
            focused,
        }
    }

    fn focus_ring(&self, r: Rect, radius: f32, t: Touch) {
        if t.focused && self.ring {
            self.canvas
                .stroke(r.inset(-3.0), radius + 3.0, 2.0, self.colors.text);
        }
    }

    pub fn toggle(&mut self, name: &str, r: Rect, on: bool, enabled: bool) -> bool {
        let id = id(name);
        let r = r.right(40.0).middle(20.0);
        let t = if enabled {
            self.touch(id, r.inset(-6.0))
        } else {
            Touch::default()
        };
        let c = self.colors;
        let at = self.ease(id, if on { 1.0 } else { 0.0 });
        let glow = self.ease(id ^ 1, if t.hover { 1.0 } else { 0.0 });
        let dim = if enabled { 1.0 } else { 0.4 };
        self.canvas.fill(r, 10.0, fade(c.hover, 0.5 + glow));
        self.canvas
            .stroke(r, 10.0, 1.0, fade(c.outline, (1.0 - at) * dim));
        self.canvas
            .fill(r, 10.0, fade(c.accent, at * (1.0 - 0.1 * glow) * dim));
        let knob = if at > 0.5 { c.on_accent } else { c.outline };
        self.canvas.circle(
            (r.l + 10.0 + 20.0 * at, r.center().1),
            6.0 + glow,
            fade(knob, dim),
        );
        let state = if on {
            crate::i18n::tr(crate::i18n::keys::ON)
        } else {
            crate::i18n::tr(crate::i18n::keys::OFF)
        };
        self.canvas.text(
            state,
            Rect::new(r.l - 38.0, r.t, 30.0, r.h()),
            Font::Body,
            Align::Center,
            fade(c.text, dim),
        );
        self.focus_ring(r, 10.0, t);
        t.clicked
    }

    pub fn button(&mut self, name: &str, r: Rect, label: &str, accent: bool) -> bool {
        let r = r.middle(32.0);
        let t = self.touch(id(name), r);
        let c = self.colors;
        let glow = self.ease(id(name) ^ 1, if t.hover { 1.0 } else { 0.0 });
        if accent {
            self.canvas.fill(
                r,
                4.0,
                fade(c.accent, if t.held { 0.8 } else { 1.0 - 0.1 * glow }),
            );
        } else {
            self.canvas.fill(r, 4.0, c.control);
            self.canvas
                .fill(r, 4.0, fade(c.hover, if t.held { 0.4 } else { glow }));
            self.canvas.stroke(r, 4.0, 1.0, fade(c.outline, 0.25));
        }
        self.canvas.text(
            label,
            r,
            Font::Body,
            Align::Center,
            if accent { c.on_accent } else { c.text },
        );
        self.focus_ring(r, 4.0, t);
        t.clicked
    }

    /// Equal parts of which one is chosen.
    pub fn choice(
        &mut self,
        name: &str,
        r: Rect,
        options: &[&str],
        chosen: usize,
    ) -> Option<usize> {
        let (r, c) = (r.middle(32.0), self.colors);
        let whole = id(name);
        let part = r.w() / options.len() as f32;
        self.canvas.fill(r, 4.0, c.control);
        self.canvas.stroke(r, 4.0, 1.0, fade(c.outline, 0.18));
        let at = self.ease(whole, chosen as f32);
        let mark = Rect::new(r.l + part * at, r.t, part, r.h());
        self.canvas
            .fill(mark.inset(2.0), 3.0, if c.dark { c.hover } else { c.thumb });
        self.canvas
            .stroke(mark.inset(2.0), 3.0, 1.0, fade(c.outline, 0.25));
        self.canvas.fill(
            Rect::new(mark.center().0 - 8.0, r.b - 5.0, 16.0, 3.0),
            1.5,
            c.accent,
        );
        let mut result = None;
        for (i, label) in options.iter().enumerate() {
            let cell = Rect::new(r.l + part * i as f32, r.t, part, r.h());
            let own = whole.wrapping_add(i as u64 + 2);
            let t = self.touch(own, cell);
            let glow = self.ease(own ^ 1, if t.hover && i != chosen { 1.0 } else { 0.0 });
            self.canvas
                .fill(cell.inset(2.0), 3.0, fade(c.hover, 0.6 * glow));
            self.canvas.text(
                label,
                cell,
                Font::Body,
                Align::Center,
                if i == chosen { c.text } else { c.dim },
            );
            self.focus_ring(cell.inset(2.0), 3.0, t);
            if t.clicked && i != chosen {
                result = Some(i);
            }
        }
        result
    }

    /// The bare track and thumb. `at` goes from 0 to 1, `steps` is for the arrow keys.
    pub fn slider(&mut self, name: &str, r: Rect, at: f32, steps: f32) -> Option<f32> {
        let id = id(name);
        let t = self.touch(id, r.middle(28.0));
        let c = self.colors;
        let (start, width) = (r.l + 10.0, r.w() - 20.0);
        let mut new = None;
        if t.held {
            new = Some(((self.input.mouse.0 - start) / width).clamp(0.0, 1.0));
        }
        for (key, by) in [
            (Key::Left, -1.0),
            (Key::Down, -1.0),
            (Key::Right, 1.0),
            (Key::Up, 1.0),
        ] {
            if self.focused_key(id, key) {
                new = Some((at + by / steps).clamp(0.0, 1.0));
                self.ring = true;
            }
        }
        let (at, y) = (new.unwrap_or(at).clamp(0.0, 1.0), r.center().1);
        let x = start + width * at;
        self.canvas.fill(
            Rect::new(start, y - 2.0, width, 4.0),
            2.0,
            fade(c.outline, 0.8),
        );
        self.canvas
            .fill(Rect::new(start, y - 2.0, width * at, 4.0), 2.0, c.accent);
        self.thumb(id, (x, y), c.accent, t);
        self.focus_ring(r.middle(28.0), 4.0, t);
        new
    }

    fn thumb(&mut self, id: Id, at: (f32, f32), inner: Rgba, t: Touch) {
        let size = self.ease(
            id ^ 1,
            if t.held {
                5.0
            } else if t.hover {
                7.0
            } else {
                6.0
            },
        );
        self.canvas.circle(at, 10.0, fade(self.colors.outline, 0.5));
        self.canvas.circle(at, 9.0, self.colors.thumb);
        self.canvas.circle(at, size, inner);
    }

    /// A line of text to edit. Returns what was typed once the user is done with it.
    pub fn text_box(
        &mut self,
        name: &str,
        r: Rect,
        value: &str,
        allowed: fn(char) -> bool,
    ) -> Option<String> {
        let (id, r, c) = (id(name), r.middle(32.0), self.colors);
        let was_focused = self.focus == Some(id);
        let t = self.touch(id, r);
        if t.focused
            && self.edit.as_ref().is_none_or(|e| e.id != id)
            && !(was_focused && self.has_key(Key::Escape))
        {
            let caret = value.chars().count();
            self.edit = Some(Edit {
                id,
                text: value.into(),
                caret,
                all_selected: true,
            });
        }
        let mut done = None;
        if let Some(edit) = self.edit.as_mut().filter(|e| e.id == id) {
            for key in &self.input.keys {
                edit.key(*key);
            }
            let typed: String = self
                .input
                .typed
                .chars()
                .filter(|c| allowed(*c))
                .take(12)
                .collect();
            if !typed.is_empty() {
                edit.insert(&typed);
            }
            if !t.focused || self.input.keys.contains(&Key::Enter) {
                done = Some(edit.text.clone());
            }
            if done.is_some() || self.input.keys.contains(&Key::Escape) {
                self.edit = None;
                self.focus = self.focus.filter(|f| *f != id);
            }
        }
        self.canvas.fill(r, 4.0, c.control);
        self.canvas
            .fill(r, 4.0, fade(c.hover, if t.hover { 0.6 } else { 0.0 }));
        self.canvas.stroke(r, 4.0, 1.0, fade(c.outline, 0.25));
        let inner = Rect {
            l: r.l + 10.0,
            r: r.r - 6.0,
            ..r
        };
        let Some((text, caret, selected)) = self
            .edit
            .as_ref()
            .filter(|e| e.id == id)
            .map(|e| (e.text.clone(), e.split().0, e.all_selected))
        else {
            self.canvas.text(
                done.as_deref().unwrap_or(value),
                inner,
                Font::Body,
                Align::Left,
                c.text,
            );
            return done;
        };
        self.canvas.fill(Rect { t: r.b - 2.0, ..r }, 1.0, c.accent);
        if selected {
            let width = self.canvas.measure(&text, Font::Body, 1000.0).0;
            self.canvas.fill(
                Rect::new(inner.l, r.t + 7.0, width, r.h() - 14.0),
                0.0,
                fade(c.accent, 0.4),
            );
        }
        self.canvas
            .text(&text, inner, Font::Body, Align::Left, c.text);
        let x = inner.l + self.canvas.measure(&caret, Font::Body, 1000.0).0;
        self.canvas
            .fill(Rect::new(x, r.t + 8.0, 1.0, r.h() - 16.0), 0.0, c.text);
        done
    }

    /// Slider with a number next to it. The slider ends at `soft`, the box accepts up to `hard`.
    pub fn number(&mut self, name: &str, r: Rect, value: f32, soft: f32, hard: f32) -> Option<f32> {
        let track = Rect { r: r.r - 76.0, ..r };
        let moved = self
            .slider(name, track, value / soft, soft)
            .map(|at| (at * soft).round());
        // Above the slider's end its thumb rests there. Only a real move may change the value.
        let moved = moved.filter(|v| *v < soft || value < soft);
        let shown = moved.unwrap_or(value);
        let typed = self
            .text_box(
                &format!("{name}#"),
                r.right(64.0),
                &format_number(shown),
                |c| c.is_ascii_digit() || c == '.' || c == ',',
            )
            .and_then(|t| t.replace(',', ".").parse::<f32>().ok())
            .map(|v| v.clamp(0.0, hard));
        typed.or(moved).filter(|v| *v != value)
    }

    /// Saturation and brightness square with a hue bar below. All values go from 0 to 1.
    pub fn color_field(&mut self, name: &str, r: Rect, [h, s, v]: [f32; 3]) -> Option<[f32; 3]> {
        let c = self.colors;
        let square = Rect { b: r.b - 32.0, ..r };
        let bar = Rect {
            t: r.b - 20.0,
            b: r.b - 4.0,
            ..r
        };
        let mut new = None;
        let field = id(name);
        let t = self.touch(field, square);
        let at = |x: f32, from: f32, to: f32| ((x - from) / (to - from)).clamp(0.0, 1.0);
        let mouse = self.input.mouse;
        if t.held {
            new = Some([
                h,
                at(mouse.0, square.l, square.r),
                1.0 - at(mouse.1, square.t, square.b),
            ]);
        }
        for (key, ds, dv) in [
            (Key::Left, -0.02, 0.0),
            (Key::Right, 0.02, 0.0),
            (Key::Up, 0.0, 0.02),
            (Key::Down, 0.0, -0.02),
        ] {
            if self.focused_key(field, key) {
                new = Some([h, (s + ds).clamp(0.0, 1.0), (v + dv).clamp(0.0, 1.0)]);
            }
        }
        let hue = id(name) ^ 4;
        let on_bar = self.touch(hue, bar);
        if on_bar.held {
            new = Some([at(mouse.0, bar.l + 8.0, bar.r - 8.0), s, v]);
        }
        for (key, by) in [(Key::Left, -0.01), (Key::Right, 0.01)] {
            if self.focused_key(hue, key) {
                new = Some([(h + by).clamp(0.0, 1.0), s, v]);
            }
        }
        let [h, s, v] = new.unwrap_or([h, s, v]);
        let pure = opaque(hsv_to_rgb([h, 1.0, 1.0]));
        self.canvas.gradient(square, 4.0, &[[1.0; 4], pure], false);
        self.canvas
            .gradient(square, 4.0, &[[0.0; 4], [0.0, 0.0, 0.0, 1.0]], true);
        let spot = (square.l + square.w() * s, square.b - square.h() * v);
        self.canvas.circle(spot, 8.0, [0.0, 0.0, 0.0, 0.6]);
        self.canvas.circle(spot, 7.0, [1.0; 4]);
        self.canvas.circle(spot, 5.0, opaque(hsv_to_rgb([h, s, v])));
        let rainbow: Vec<_> = (0..=6)
            .map(|i| opaque(hsv_to_rgb([i as f32 / 6.0, 1.0, 1.0])))
            .collect();
        self.canvas.gradient(bar, 8.0, &rainbow, false);
        self.thumb(
            hue,
            (bar.l + 8.0 + (bar.w() - 16.0) * h, bar.center().1),
            pure,
            on_bar,
        );
        self.canvas.stroke(square, 4.0, 1.0, fade(c.outline, 0.3));
        self.focus_ring(square, 4.0, t);
        self.focus_ring(bar, 8.0, on_bar);
        new
    }

    /// A round color sample that can be clicked.
    pub fn sample(&mut self, name: &str, at: (f32, f32), color: Rgba, chosen: bool) -> bool {
        let r = Rect::new(at.0 - 13.0, at.1 - 13.0, 26.0, 26.0);
        let t = self.touch(id(name), r);
        let size = self.ease(id(name), if t.hover { 13.0 } else { 12.0 });
        self.canvas.circle(at, size, color);
        self.canvas.stroke(
            r.inset(13.0 - size),
            size,
            1.0,
            fade(self.colors.outline, 0.4),
        );
        if chosen {
            self.canvas
                .stroke(r.inset(-2.0), 15.0, 2.0, self.colors.accent);
        }
        self.focus_ring(r, 13.0, t);
        t.clicked
    }

    /// Clickable area with its own drawing, used for the navigation and the mode tiles.
    pub fn area(&mut self, name: &str, r: Rect, radius: f32) -> (Touch, f32) {
        let t = self.touch(id(name), r);
        let glow = self.ease(id(name), if t.hover { 1.0 } else { 0.0 });
        self.focus_ring(r.inset(2.0), radius, t);
        (t, glow)
    }
}

pub fn format_number(v: f32) -> String {
    format!("{}", (f64::from(v) * 100.0).round() / 100.0)
}

fn opaque([r, g, b]: [f32; 3]) -> Rgba {
    [r, g, b, 1.0]
}

pub fn hsv_to_rgb([h, s, v]: [f32; 3]) -> [f32; 3] {
    let channel = |n: f32| {
        let k = (n + h * 6.0) % 6.0;
        v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)
    };
    [channel(5.0), channel(3.0), channel(1.0)]
}

pub fn rgb_to_hsv([r, g, b]: [f32; 3]) -> [f32; 3] {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    let h = if d == 0.0 {
        0.0
    } else if max == r {
        ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    [h / 6.0, if max == 0.0 { 0.0 } else { d / max }, max]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_survive_the_round_trip() {
        for rgb in [
            0x000000u32,
            0xffffff,
            0xff0000,
            0x00ff00,
            0x0000ff,
            0x4ca6ff,
            0x123456,
            0xfedcba,
            0x7f7f7f,
        ] {
            let split = [16, 8, 0].map(|s| (rgb >> s & 0xff) as f32 / 255.0);
            let back = hsv_to_rgb(rgb_to_hsv(split)).map(|c| (c * 255.0).round() as u32);
            assert_eq!(back[0] << 16 | back[1] << 8 | back[2], rgb, "{rgb:06x}");
        }
    }

    #[test]
    fn editing_text() {
        let mut e = Edit {
            id: 1,
            text: "12".into(),
            caret: 2,
            all_selected: true,
        };
        e.insert("3");
        assert_eq!((e.text.as_str(), e.caret), ("3", 1));
        e.insert("45");
        e.key(Key::Left);
        e.key(Key::Backspace);
        assert_eq!((e.text.as_str(), e.caret), ("35", 1));
        e.key(Key::Delete);
        e.key(Key::Delete);
        assert_eq!(e.text, "3");
        e.key(Key::SelectAll);
        e.key(Key::Backspace);
        e.key(Key::Backspace);
        assert_eq!((e.text.as_str(), e.caret), ("", 0));
    }

    #[test]
    fn numbers_are_short() {
        assert_eq!(format_number(12.0), "12");
        assert_eq!(format_number(0.7), "0.7");
        assert_eq!(format_number(1.255), "1.25");
    }
}
