//! Frame composition: paints one full lock-screen frame (background, clock,
//! date, avatar, password field, status line) into a `tiny_skia::Pixmap`,
//! then copies it into a Wayland `wl_shm` buffer.
//!
//! The look, the sizes and the motion are those of the lock screen in the BOS
//! desktop mockup, and breadgreet's login has the same.
//!
//! Motion: every effect is driven by progress inputs (see [`FrameInputs`])
//! that `state.rs` computes from timestamps; this module only turns progress
//! into pixels, so the whole timeline is unit-testable off a compositor (see
//! `breadlock-preview`, which renders frames to PNG).
//!
//! tiny-skia's in-memory pixel format is byte-order RGBA; `wl_shm`'s
//! `Argb8888` format is host-endian `0xAARRGGBB`, i.e. byte-order BGRA on
//! little-endian machines. [`blit_to_shm`] does the swizzle.

use crate::background::Background;
use breadlock_ui::painter::{rounded_rect, TextRenderer};
use breadlock_ui::theme::{ink_on, tiny_skia_color};
use std::time::Instant;
use tiny_skia::{Color, FillRule, Paint, Path, Pixmap, Stroke, Transform};

/// Until everything is in its place.
pub const APPEAR_MS: u64 = 800;
/// How long the clock takes to get back to the bar.
pub const UNLOCK_MS: u64 = 620;
/// Wrong-password shake duration. The message stays up until
/// `input.fail_timeout_ms`.
pub const SHAKE_MS: u64 = 380;
/// Newest password-dot pop-in duration.
pub const DOT_POP_MS: u64 = 200;
/// Minute-rollover crossfade duration.
pub const CLOCK_CROSSFADE_MS: u64 = 300;
/// Redraw cadence while any fast animation is in flight (~60 Hz).
pub const ANIM_FRAME_MS: u64 = 16;
/// Cadence while only slow effects are running (caret, Ken Burns pan).
pub const SLOW_FRAME_MS: u64 = 62;
/// How long a new status line takes to fade in.
pub const STATUS_FADE_MS: u64 = 200;
/// How long the idle auto-dim takes to ramp from 0 to full, in milliseconds.
pub const IDLE_DIM_RAMP_MS: u64 = 8000;

/// How much of the wallpaper the background colour covers.
const VEIL: f32 = 0.58;
/// How much light the idle auto-dim takes away at full progress.
const IDLE_DIM: f32 = 0.35;

/// The middle of the clock, as a part of the height of the screen. Knead moves
/// its own clock to the same place while it locks.
const CLOCK_AT: f32 = 0.405;
const CLOCK_SIZE: f32 = 118.0;
/// Space between the letters, as a part of their size.
const CLOCK_SPACING: f32 = -0.02;
/// The bar's clock: its size, and its middle from the top of the screen.
const BAR_CLOCK_SIZE: f32 = 14.0;
const BAR_CLOCK_Y: f32 = 20.0;
/// How far below the middle of the clock the middle of each part is.
const DATE_AT: f32 = 78.0;
const AVATAR_AT: f32 = 170.0;
const FIELD_AT: f32 = 237.0;
const STATUS_AT: f32 = 280.0;
const INFO_AT: f32 = 308.0;
const DATE_SIZE: f32 = 13.5;
const AVATAR_RADIUS: f32 = 32.0;
const INITIAL_SIZE: f32 = 27.0;
const FIELD_W: f32 = 270.0;
const FIELD_H: f32 = 46.0;
const FIELD_RADIUS: f32 = 20.0;
const FIELD_PADDING: f32 = 14.0;
const FIELD_SIZE: f32 = 16.0;
const STATUS_SIZE: f32 = 12.5;
/// Text that matters less.
const MUTED: f32 = 0.6;
/// A screen smaller than this, either way, gets everything smaller.
const SMALLEST: f32 = 600.0;

const DOT_R: f32 = 3.5;
const DOT_GAP: f32 = 12.0;
const CARET_W: f32 = 1.5;
const CARET_H: f32 = 20.0;
/// Caret blinks per second while idle; solid for the first `CARET_HOLD_S`
/// after a keystroke (terminal-style).
const CARET_BLINK_HZ: f32 = 1.8;
const CARET_HOLD_S: f32 = 0.5;

/// When each part starts to rise into place, in order from the date down.
const RISE_FROM_MS: f32 = 200.0;
const RISE_EACH_MS: f32 = 50.0;
const RISE_MS: f32 = 450.0;
const RISE_PX: f32 = 26.0;
/// On the way out they drop instead.
const DROP_MS: f32 = 180.0;
const DROP_PX: f32 = 20.0;
const TRAVEL_MS: f32 = 640.0;
const VEIL_IN_MS: f32 = 460.0;
const VEIL_OUT_MS: f32 = 520.0;
/// One breath of the avatar while a password is checked.
const BREATH_S: f32 = 1.1;

pub struct FrameInputs<'a> {
    /// In pixels, of which there are `scale` to each unit of size.
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    pub background: &'a Background,
    pub palette: &'a breadlock_ui::theme::Palette,
    pub font_family: &'a str,
    pub clock_text: &'a str,
    /// Date line under the clock. Empty string hides it.
    pub date_text: &'a str,
    /// Minute-rollover crossfade: `(previous clock text, raw 0..1 progress)`.
    pub clock_old: Option<(&'a str, f32)>,
    /// The clock comes out of the bar, and goes back there. Not if the
    /// compositor moves one of its own.
    pub clock_travels: bool,
    /// The letter in the avatar.
    pub initial: &'a str,
    pub password_len: usize,
    /// The actual password text: only read when `reveal` is true (hold-to-
    /// reveal renders the plain characters instead of dots).
    pub password: &'a str,
    /// True while the reveal key (Tab) is held; dots render as the plain
    /// characters.
    pub reveal: bool,
    /// Caps Lock is on: said below the field when there is nothing else to say.
    pub caps_lock: bool,
    /// Active keyboard layout index: said there too when not 0.
    pub layout_index: u32,
    /// Idle auto-dim progress 0..1 (0 = disabled/not idle).
    pub idle_dim: f32,
    /// Raw 0..1 progress of the wrong-password shake. 0 when not failed.
    pub failed_t: f32,
    /// Raw 0..1 progress of the newest dot's pop-in. 1 when no pop is live.
    pub dot_pop_t: f32,
    /// Seconds since the most recent keystroke (caret solid/blink behavior).
    pub keystroke_age: Option<f32>,
    /// Monotonic seconds since app start (idle caret blink cadence, Ken Burns
    /// pan phase).
    pub t_secs: f32,
    /// Seconds that a password has been checked for, if the avatar shows it.
    pub checking_s: Option<f32>,
    /// How far a new status line has faded in (0..1).
    pub status_t: f32,
    pub status_text: Option<&'a str>,
    /// Now-playing / battery line below everything else (D-Bus status). Empty string
    /// hides it.
    pub info_text: &'a str,
    /// Raw 0..1 lock-appear progress (pre-ease). 1 is rest pose.
    pub appear_t: f32,
    /// Raw 0..1 unlock progress (pre-ease). 0 when not unlocking.
    pub unlock_t: f32,
    /// Sub-pixel bilinear panning for the background. True on slow idle frames
    /// (the Ken Burns drift is ~1 px/frame there and integer steps read as
    /// judder); false on 60 fps animation frames, where the pan moves < 0.2 px
    /// per frame and the bilinear pass would blow the 16 ms budget.
    pub smooth_pan: bool,
}

/// CSS's `cubic-bezier`, for `t` in 0..1.
fn bezier((x1, y1, x2, y2): (f32, f32, f32, f32), t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t == 0.0 || t == 1.0 {
        return t;
    }
    let along = |a: f32, b: f32, s: f32| {
        let r = 1.0 - s;
        3.0 * r * r * s * a + 3.0 * r * s * s * b + s * s * s
    };
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..18 {
        let middle = (low + high) / 2.0;
        if along(x1, x2, middle) < t {
            low = middle;
        } else {
            high = middle;
        }
    }
    along(y1, y2, (low + high) / 2.0)
}

/// A little too far, and back.
fn spring(t: f32) -> f32 {
    bezier((0.3, 1.32, 0.45, 1.0), t)
}

fn ease_in(t: f32) -> f32 {
    bezier((0.42, 0.0, 1.0, 1.0), t)
}

fn ease_out(t: f32) -> f32 {
    bezier((0.0, 0.0, 0.58, 1.0), t)
}

/// Where the field is in its shake: off to one side, and back.
fn shake_x(t: f32) -> f32 {
    const STOPS: [f32; 6] = [0.0, -10.0, 9.0, -6.0, 4.0, 0.0];
    let along = t.clamp(0.0, 1.0) * (STOPS.len() - 1) as f32;
    let at = (along as usize).min(STOPS.len() - 2);
    STOPS[at] + (STOPS[at + 1] - STOPS[at]) * (along - at as f32)
}

/// Linear 0..1 progress since `started` over `duration_ms`.
pub fn unit_progress(started: Instant, duration_ms: u64) -> f32 {
    let dur = duration_ms as f32 / 1000.0;
    if dur <= 0.0 {
        return 1.0;
    }
    (started.elapsed().as_secs_f32() / dur).clamp(0.0, 1.0)
}

/// The colour over the wallpaper, and how much light is left after that. The
/// graphics path does the same sums in its shader.
pub fn veil(inputs: &FrameInputs) -> (Color, f32) {
    let there = if inputs.clock_travels {
        let come = ease_out(inputs.appear_t * APPEAR_MS as f32 / VEIL_IN_MS);
        come * (1.0 - ease_in(inputs.unlock_t * UNLOCK_MS as f32 / VEIL_OUT_MS))
    } else {
        1.0
    };
    let mut colour = tiny_skia_color(&inputs.palette.background);
    colour.set_alpha((VEIL * there).clamp(0.0, 1.0));
    (colour, 1.0 - IDLE_DIM * inputs.idle_dim * there)
}

/// Puts the veil over a full-screen pixmap, in place and in one pass: this is
/// the largest recurring cost of the software renderer. Alpha is left alone,
/// because the lock surface is opaque.
fn draw_veil(pixmap: &mut Pixmap, (colour, light): (Color, f32)) {
    let covered = colour.alpha();
    if covered == 0.0 && light == 1.0 {
        return;
    }
    let table = |c: f32| -> [u8; 256] {
        std::array::from_fn(|v| {
            let mixed = v as f32 * (1.0 - covered) + c * 255.0 * covered;
            (mixed * light).round() as u8
        })
    };
    let tables = [colour.red(), colour.green(), colour.blue()].map(table);
    for pixel in pixmap.data_mut().chunks_exact_mut(4) {
        for (value, table) in pixel.iter_mut().zip(&tables) {
            *value = table[usize::from(*value)];
        }
    }
}

fn faded(mut color: Color, alpha: f32) -> Color {
    color.apply_opacity(alpha.clamp(0.0, 1.0));
    color
}

/// Bounding rect of the lock-screen chrome (clock, date, pill, status) in
/// surface pixels: the GPU path uses it to know which region of the chrome
/// texture was drawn (and therefore needs uploading each frame).
///
/// Empty is `(+∞, +∞, −∞, −∞)` so [`ChromeRect::expand`] can seed from the
/// first real box. `(0,0,0,0)` as a start made `0.min(clock_x)` stick at the
/// origin and the GPU uploaded a huge/wrong dirty rect.
#[derive(Debug, Clone, Copy)]
pub struct ChromeRect {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

impl Default for ChromeRect {
    fn default() -> Self {
        Self {
            x0: f32::INFINITY,
            y0: f32::INFINITY,
            x1: f32::NEG_INFINITY,
            y1: f32::NEG_INFINITY,
        }
    }
}

impl ChromeRect {
    fn expand(&mut self, x0: f32, y0: f32, x1: f32, y1: f32) {
        self.x0 = self.x0.min(x0);
        self.y0 = self.y0.min(y0);
        self.x1 = self.x1.max(x1);
        self.y1 = self.y1.max(y1);
    }

    #[allow(dead_code)]
    fn is_empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }
}

/// Composes one frame. Returns `None` only if `width`/`height` are degenerate
/// (a `0x0` `configure`, which some compositors send transiently).
pub fn compose(text: &mut TextRenderer, inputs: &FrameInputs) -> Option<Pixmap> {
    let mut pixmap = Pixmap::new(inputs.width, inputs.height)?;
    compose_impl(&mut pixmap, text, inputs, None);
    Some(pixmap)
}

/// Composes only the chrome (clock, date, avatar, field, status) into a transparent
/// `pixmap`, returning the bounding rect of everything drawn. The background
/// and veil are the GPU's job in the accelerated path; each element applies
/// its appear/unlock alpha once (the veil lives on the wallpaper, not baked
/// into chrome colors).
pub fn compose_chrome(
    pixmap: &mut Pixmap,
    text: &mut TextRenderer,
    inputs: &FrameInputs,
) -> ChromeRect {
    pixmap.fill(Color::TRANSPARENT);
    let mut rect = ChromeRect::default();
    compose_impl(pixmap, text, inputs, Some(&mut rect));
    rect
}

/// What everything is drawn with. Places are in units of size, and `unit` is
/// how many pixels one of them is.
struct Pen<'a> {
    pixmap: &'a mut Pixmap,
    text: &'a mut TextRenderer,
    font: &'a str,
    rects: Option<&'a mut ChromeRect>,
    unit: f32,
}

impl Pen<'_> {
    fn touched(&mut self, x: f32, y: f32, w: f32, h: f32) {
        let u = self.unit;
        if let Some(rect) = self.rects.as_deref_mut() {
            // Smooth edges reach a little further.
            rect.expand(
                x * u - 2.0,
                y * u - 2.0,
                (x + w) * u + 2.0,
                (y + h) * u + 2.0,
            );
        }
    }

    fn paint(color: Color) -> Paint<'static> {
        let mut paint = Paint::default();
        paint.set_color(color);
        paint.anti_alias = true;
        paint
    }

    fn fill(&mut self, path: Option<Path>, color: Color) {
        let Some(path) = path.filter(|_| color.alpha() > 0.0) else {
            return;
        };
        let b = path.bounds();
        self.touched(b.x(), b.y(), b.width(), b.height());
        let scale = Transform::from_scale(self.unit, self.unit);
        self.pixmap
            .fill_path(&path, &Self::paint(color), FillRule::Winding, scale, None);
    }

    fn outline(&mut self, path: Option<Path>, width: f32, color: Color) {
        let Some(path) = path.filter(|_| color.alpha() > 0.0) else {
            return;
        };
        let b = path.bounds();
        self.touched(
            b.x() - width,
            b.y() - width,
            b.width() + width * 2.0,
            b.height() + width * 2.0,
        );
        let stroke = Stroke {
            width,
            ..Stroke::default()
        };
        let scale = Transform::from_scale(self.unit, self.unit);
        self.pixmap
            .stroke_path(&path, &Self::paint(color), &stroke, scale, None);
    }

    fn write(&mut self, line: &str, size: f32, color: Color, middle: (f32, f32)) {
        self.write_scaled(line, size, 0.0, 1.0, color, middle);
    }

    /// One line around a point. Up and down that is the middle of a capital, so
    /// that the line stays where it is whatever it says. `scale` shrinks it,
    /// for text that is moving.
    fn write_scaled(
        &mut self,
        line: &str,
        size: f32,
        spacing: f32,
        scale: f32,
        color: Color,
        (x, y): (f32, f32),
    ) {
        if color.alpha() <= 0.0 || line.is_empty() {
            return;
        }
        let whole = size * self.unit;
        let (top, height) = self.text.measure_box_spaced("H", self.font, whole, 0.0);
        let size = whole * scale;
        let wide = self
            .text
            .measure_line_spaced(line, self.font, size, spacing);
        // The space after the last letter does not count.
        let left = x * self.unit - (wide - spacing * size) / 2.0;
        let up = y * self.unit - (top + height / 2.0) * scale;
        self.text
            .draw_line_spaced(self.pixmap, line, self.font, size, color, left, up, spacing);
        let u = self.unit;
        self.touched(left / u, up / u, wide / u, size * 1.4 / u);
    }
}

/// Shared body of [`compose`] / [`compose_chrome`]. With `rects`, the
/// background/veil are skipped (chrome-only) and each drawn element's box is
/// recorded.
fn compose_impl(
    pixmap: &mut Pixmap,
    text: &mut TextRenderer,
    inputs: &FrameInputs,
    rects: Option<&mut ChromeRect>,
) {
    if rects.is_none() {
        inputs
            .background
            .paint(pixmap, inputs.t_secs, inputs.smooth_pan);
        draw_veil(pixmap, veil(inputs));
    }
    let scale = inputs.scale.max(1.0);
    let (w, h) = (inputs.width as f32 / scale, inputs.height as f32 / scale);
    // How much smaller things are on a small screen.
    let fit = (w.min(h) / SMALLEST).clamp(0.1, 1.0);
    let mut pen = Pen {
        pixmap,
        text,
        font: inputs.font_family,
        rects,
        unit: scale * fit,
    };
    let (w, h) = (w / fit, h / fit);

    let palette = inputs.palette;
    let back = tiny_skia_color(&palette.background);
    let ink = tiny_skia_color(ink_on(&palette.background));
    let accent = tiny_skia_color(&palette.color4);
    let on_accent = tiny_skia_color(ink_on(&palette.color4));

    let since = inputs.appear_t * APPEAR_MS as f32;
    let leaving = inputs.unlock_t * UNLOCK_MS as f32;
    let (x, clock_y) = (w / 2.0, h * CLOCK_AT);

    // How solid a part is, and how far below its place.
    let part = |order: f32| {
        let risen = spring((since - RISE_FROM_MS - order * RISE_EACH_MS) / RISE_MS);
        let dropped = ease_in(leaving / DROP_MS);
        (
            risen.clamp(0.0, 1.0) * (1.0 - dropped),
            RISE_PX * (1.0 - risen) + DROP_PX * dropped,
        )
    };

    // ---- The clock, on its way out of the bar, back into it, or at rest.
    let away = if !inputs.clock_travels {
        0.0
    } else if leaving > 0.0 {
        bezier((0.5, 0.0, 0.15, 1.0), inputs.unlock_t)
    } else {
        1.0 - spring(since / TRAVEL_MS)
    };
    let small = 1.0 + (BAR_CLOCK_SIZE / CLOCK_SIZE / fit - 1.0) * away;
    let y = clock_y + (BAR_CLOCK_Y / fit - clock_y) * away;
    let changed = inputs.clock_old.map_or(1.0, |(_, t)| t.clamp(0.0, 1.0));
    if let Some((old, _)) = inputs.clock_old {
        let color = faded(ink, 1.0 - changed);
        let at = (x, y - 6.0 * changed);
        pen.write_scaled(old, CLOCK_SIZE, CLOCK_SPACING, small, color, at);
    }
    pen.write_scaled(
        inputs.clock_text,
        CLOCK_SIZE,
        CLOCK_SPACING,
        small,
        faded(ink, changed),
        (x, y + 6.0 * (1.0 - changed)),
    );

    // ---- The date.
    let (alpha, down) = part(0.0);
    let at = (x, clock_y + DATE_AT + down);
    pen.write(inputs.date_text, DATE_SIZE, faded(ink, alpha), at);

    // ---- Who it is. Breathes while the password is checked.
    let (alpha, down) = part(1.0);
    let breath = inputs.checking_s.map_or(1.0, |s| {
        let wave = (s / BREATH_S * std::f32::consts::TAU).cos();
        0.775 + 0.225 * wave
    });
    let alpha = alpha * breath;
    let y = clock_y + AVATAR_AT + down;
    let circle = tiny_skia::PathBuilder::from_circle(x, y, AVATAR_RADIUS);
    pen.fill(circle, faded(accent, alpha));
    let color = faded(on_accent, alpha);
    pen.write(inputs.initial, INITIAL_SIZE, color, (x, y));

    // ---- The field.
    let (alpha, down) = part(2.0);
    let field_x = x + shake_x(inputs.failed_t);
    let y = clock_y + FIELD_AT + down;
    let shape = |grow: f32| {
        rounded_rect(
            field_x - FIELD_W / 2.0 - grow,
            y - FIELD_H / 2.0 - grow,
            FIELD_W + grow * 2.0,
            FIELD_H + grow * 2.0,
            FIELD_RADIUS + grow,
        )
    };
    pen.fill(shape(0.0), faded(back, 0.8 * alpha));
    pen.outline(shape(3.0), 2.0, faded(accent, alpha));
    let room = FIELD_W - FIELD_PADDING * 2.0;
    let dots = inputs.password_len.min((room / DOT_GAP) as usize);
    if dots == 0 {
        let color = faded(ink, MUTED * alpha);
        pen.write("Password", FIELD_SIZE, color, (field_x, y));
    } else if inputs.reveal {
        let unit = pen.unit;
        let shown = ellipsize(
            pen.text,
            inputs.password,
            inputs.font_family,
            FIELD_SIZE * unit,
            room * unit,
        );
        pen.write(&shown, FIELD_SIZE, faded(ink, alpha), (field_x, y));
    } else {
        let first = field_x - (dots - 1) as f32 * DOT_GAP / 2.0;
        for i in 0..dots {
            let grown = if i == dots - 1 {
                spring(inputs.dot_pop_t).max(0.1)
            } else {
                1.0
            };
            let at = first + i as f32 * DOT_GAP;
            let dot = tiny_skia::PathBuilder::from_circle(at, y, DOT_R * grown);
            pen.fill(dot, faded(ink, alpha));
        }
        let blink = match inputs.keystroke_age {
            Some(age) if age < CARET_HOLD_S => 0.0,
            Some(age) => ((age - CARET_HOLD_S) * CARET_BLINK_HZ) % 1.0,
            None => (inputs.t_secs * CARET_BLINK_HZ) % 1.0,
        };
        if blink < 0.5 && inputs.checking_s.is_none() {
            let at = first + dots as f32 * DOT_GAP - DOT_GAP / 2.0 + 1.0;
            let caret = rounded_rect(at, y - CARET_H / 2.0, CARET_W, CARET_H, 0.5);
            pen.fill(caret, faded(ink, alpha));
        }
    }

    // ---- What there is to say, and below that what is playing.
    let (alpha, down) = part(3.0);
    let keys = keys_text(inputs.caps_lock, inputs.layout_index);
    let y = clock_y + STATUS_AT + down;
    match inputs.status_text {
        Some(status) => {
            let color = faded(ink, alpha * inputs.status_t);
            pen.write(status, STATUS_SIZE, color, (x, y));
        }
        None => pen.write(&keys, STATUS_SIZE, faded(ink, MUTED * alpha), (x, y)),
    }
    if !inputs.info_text.is_empty() {
        let unit = pen.unit;
        let shown = ellipsize(
            pen.text,
            inputs.info_text,
            inputs.font_family,
            STATUS_SIZE * unit,
            w * 0.7 * unit,
        );
        let at = (x, clock_y + INFO_AT + down);
        pen.write(&shown, STATUS_SIZE, faded(ink, MUTED * alpha), at);
    }
}

/// What about the keyboard could make a right password wrong.
fn keys_text(caps_lock: bool, layout_index: u32) -> String {
    match (caps_lock, layout_index) {
        (true, 0) => "Caps Lock is on".into(),
        (true, n) => format!("Caps Lock is on · Layout {}", n + 1),
        (false, 0) => String::new(),
        (false, n) => format!("Layout {}", n + 1),
    }
}

/// Truncates `line` so it fits in `max_w`,
/// appending an ellipsis when trimmed. Shared by hold-to-reveal and the
/// now-playing/battery line. Kept out of `compose` so the borrow of `text`
/// ends before the draw call.
fn ellipsize(
    text: &mut TextRenderer,
    line: &str,
    font_family: &str,
    size: f32,
    max_w: f32,
) -> String {
    let mut shown = line;
    let mut ellipsis = "";
    loop {
        let candidate = format!("{shown}{ellipsis}");
        if text.measure_line(&candidate, font_family, size) <= max_w || shown.is_empty() {
            return candidate;
        }
        // Trim one char at a time until it fits.
        shown = &shown[..shown
            .char_indices()
            .nth_back(1)
            .map(|(i, _)| i)
            .unwrap_or(0)];
        ellipsis = "…";
    }
}

/// Copies a composed frame into a `wl_shm` `Argb8888` buffer, swizzling
/// tiny-skia's RGBA byte order to the host-endian `0xAARRGGBB` `wl_shm`
/// expects (BGRA bytes on little-endian, which is every target this ships
/// on).
pub fn blit_to_shm(pixmap: &Pixmap, shm_bytes: &mut [u8]) {
    let (chunks, _remainder) = shm_bytes.as_chunks_mut::<4>();
    for (src, dst) in pixmap.pixels().iter().zip(chunks.iter_mut()) {
        dst[0] = src.blue();
        dst[1] = src.green();
        dst[2] = src.red();
        dst[3] = src.alpha();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use breadlock_ui::theme::Palette;

    fn inputs<'a>(background: &'a Background, palette: &'a Palette) -> FrameInputs<'a> {
        FrameInputs {
            width: 1200,
            height: 800,
            scale: 1.0,
            background,
            palette,
            font_family: "sans-serif",
            clock_text: "12:34",
            date_text: "Friday 21 August",
            clock_old: None,
            clock_travels: true,
            initial: "B",
            password_len: 0,
            password: "",
            reveal: false,
            caps_lock: false,
            layout_index: 0,
            idle_dim: 0.0,
            failed_t: 0.0,
            dot_pop_t: 1.0,
            keystroke_age: None,
            t_secs: 0.0,
            checking_s: None,
            status_t: 1.0,
            status_text: None,
            info_text: "",
            appear_t: 1.0,
            unlock_t: 0.0,
            smooth_pan: false,
        }
    }

    fn chrome(inputs: &FrameInputs) -> (Pixmap, ChromeRect) {
        let mut pixmap = Pixmap::new(inputs.width, inputs.height).unwrap();
        let rect = compose_chrome(&mut pixmap, &mut TextRenderer::new(), inputs);
        (pixmap, rect)
    }

    #[test]
    fn curves_start_and_end_where_they_should() {
        for curve in [spring, ease_in, ease_out] {
            assert_eq!((curve(-1.0), curve(0.0)), (0.0, 0.0));
            assert_eq!((curve(1.0), curve(2.0)), (1.0, 1.0));
        }
        assert!((bezier((0.0, 0.0, 1.0, 1.0), 0.3) - 0.3).abs() < 0.001);
        assert!((1..100).any(|t| spring(t as f32 / 100.0) > 1.01), "too far");
        assert_eq!(
            (shake_x(0.0), shake_x(0.2), shake_x(1.0)),
            (0.0, -10.0, 0.0)
        );
    }

    #[test]
    fn the_veil_comes_and_goes_unless_the_compositor_does_that() {
        let (bg, palette) = (Background::Color(Color::WHITE), Palette::default());
        let mut at = inputs(&bg, &palette);
        assert!((veil(&at).0.alpha() - VEIL).abs() < 0.001);
        at.idle_dim = 1.0;
        assert!((veil(&at).1 - (1.0 - IDLE_DIM)).abs() < 0.001);
        at.unlock_t = 1.0;
        assert_eq!((veil(&at).0.alpha(), veil(&at).1), (0.0, 1.0));
        (at.unlock_t, at.appear_t) = (0.0, 0.0);
        assert_eq!(veil(&at).0.alpha(), 0.0);
        at.clock_travels = false;
        assert!((veil(&at).0.alpha() - VEIL).abs() < 0.001);
    }

    #[test]
    fn the_veil_keeps_the_picture_solid() {
        let mut p = Pixmap::new(2, 2).unwrap();
        p.fill(Color::WHITE);
        draw_veil(&mut p, (Color::from_rgba(0.0, 0.0, 0.0, 0.5).unwrap(), 0.5));
        let pixel = p.pixels()[3];
        assert_eq!((pixel.red(), pixel.alpha()), (64, 255));
    }

    #[test]
    fn everything_drawn_is_inside_the_rect() {
        let (bg, palette) = (Background::Color(Color::BLACK), Palette::default());
        let mut at = inputs(&bg, &palette);
        (at.password_len, at.info_text) = (5, "A song");
        at.status_text = Some("That password didn't work. Try again.");
        for (appear, unlock, failed) in [
            (0.1, 0.0, 0.0),
            (0.6, 0.0, 0.0),
            (1.0, 0.0, 0.3),
            (1.0, 0.5, 0.0),
        ] {
            (at.appear_t, at.unlock_t, at.failed_t) = (appear, unlock, failed);
            let (pixmap, rect) = chrome(&at);
            for (i, pixel) in pixmap.pixels().iter().enumerate() {
                let (x, y) = ((i % 1200) as f32, (i / 1200) as f32);
                let inside =
                    x >= rect.x0.floor() && x <= rect.x1 && y >= rect.y0.floor() && y <= rect.y1;
                assert!(inside || pixel.alpha() == 0, "{x} {y} at {appear} {unlock}");
            }
        }
    }

    #[test]
    fn the_clock_goes_from_the_bar_and_back() {
        let (bg, palette) = (Background::Color(Color::BLACK), Palette::default());
        let mut at = inputs(&bg, &palette);
        at.appear_t = 0.0;
        assert!(chrome(&at).1.y1 < 40.0, "in the bar");
        at.clock_travels = false;
        assert!(chrome(&at).1.y0 > 200.0, "already there");
        (at.clock_travels, at.appear_t, at.unlock_t) = (true, 1.0, 1.0);
        let (pixmap, _) = chrome(&at);
        let below = &pixmap.pixels()[1200 * 60..];
        assert!(
            below.iter().all(|p| p.alpha() == 0),
            "back, and all else gone"
        );
    }

    #[test]
    fn a_finer_screen_gets_more_pixels_and_not_smaller_things() {
        let (bg, palette) = (Background::Color(Color::BLACK), Palette::default());
        let mut at = inputs(&bg, &palette);
        let one = chrome(&at).1;
        (at.width, at.height, at.scale) = (2400, 1600, 2.0);
        let two = chrome(&at).1;
        assert!(((two.x1 - two.x0) / (one.x1 - one.x0) - 2.0).abs() < 0.1);
        // And a tiny one still has room for everything.
        (at.width, at.height, at.scale) = (400, 300, 1.0);
        assert!(chrome(&at).1.y1 <= 300.0);
    }

    #[test]
    fn a_locked_keyboard_is_mentioned() {
        assert_eq!(keys_text(false, 0), "");
        assert_eq!(keys_text(true, 0), "Caps Lock is on");
        assert_eq!(keys_text(false, 1), "Layout 2");
    }

    #[test]
    fn blit_swizzles_rgba_to_bgra() {
        let mut pixmap = Pixmap::new(1, 1).unwrap();
        pixmap.fill(Color::from_rgba8(10, 20, 30, 255));
        let mut shm = vec![0u8; 4];
        blit_to_shm(&pixmap, &mut shm);
        assert_eq!(shm, vec![30, 20, 10, 255]);
    }

    #[test]
    fn a_long_line_is_cut_to_fit() {
        let mut text = TextRenderer::new();
        assert_eq!(
            ellipsize(&mut text, "hunter2", "sans-serif", 14.0, 200.0),
            "hunter2"
        );
        let long = "a".repeat(200);
        let fitted = ellipsize(&mut text, &long, "sans-serif", 14.0, 60.0);
        assert!(fitted.ends_with('…') && fitted.len() < long.len());
        assert!(text.measure_line(&fitted, "sans-serif", 14.0) <= 60.0);
    }
}
