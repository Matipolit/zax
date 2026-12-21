//! The design values every widget uses, and where they come from.
//!
//! Colours are made in OKLCH from one accent: the neutrals take its hue at a small chroma, so they
//! sit with whatever accent is set; surfaces step lighter as they rise (dark) or sit on white
//! (light); status colours keep fixed hues at a lightness that reads on the canvas. The accent,
//! light or dark, and the fonts come from Plasma (`kdeglobals`), read once at start.

use std::path::PathBuf;
use std::time::Duration;

use crate::motion::{Ease, Transition, to_linear, to_srgb};
use crate::ui::{Color, rgb};

/// Spacing, logical pixels: every gap and padding is one of these.
pub mod space {
    pub const XS: f32 = 4.0;
    pub const S: f32 = 8.0;
    pub const M: f32 = 12.0;
    pub const L: f32 = 16.0;
    pub const XL: f32 = 24.0;
    pub const XXL: f32 = 32.0;
}

/// Corner radii, logical pixels.
pub mod radius {
    /// Chips, inline code, compact controls.
    pub const SMALL: f32 = 4.0;
    /// Buttons, fields, rows, panels, popups.
    pub const MEDIUM: f32 = 6.0;
    /// Cards, modals.
    pub const LARGE: f32 = 8.0;
    /// Pills and toggles: as round as the box allows.
    pub const FULL: f32 = 9999.0;

    /// The radius of a box inset by `inset` in a box of radius `outer`, their corners
    /// concentric: a menu's row in its card, a field's highlight in the field.
    pub const fn inside(outer: f32, inset: f32) -> f32 {
        if outer > inset { outer - inset } else { 0.0 }
    }
}

/// A font size and the line height it sits on, logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypeSize {
    pub size: f32,
    pub line: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TypeScale {
    pub caption: TypeSize,
    pub small: TypeSize,
    pub body: TypeSize,
    pub title: TypeSize,
    pub heading: TypeSize,
}

impl TypeScale {
    fn steps(&self) -> [TypeSize; 5] {
        [self.caption, self.small, self.body, self.title, self.heading]
    }

    /// The line height of a size on the scale; `None` off it.
    pub fn line_for(&self, size: f32) -> Option<f32> {
        self.steps().iter().find(|t| t.size == size).map(|t| t.line)
    }

    /// A Markdown heading's step in text of size `base`: level 1 two steps up, level 2 one;
    /// deeper levels stay at `base` (and are only bolder).
    pub fn heading_step(&self, base: f32, level: u16) -> Option<TypeSize> {
        let above: Vec<TypeSize> = self.steps().into_iter().filter(|t| t.size > base).take(2).collect();
        match level {
            1 => above.last().copied(),
            2 => above.first().copied(),
            _ => None,
        }
    }
}

/// A shadow under a box: moved by `offset`, grown by `spread`, blurred by a Gaussian of `blur`
/// (its sigma), logical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadow {
    pub offset: (f32, f32),
    pub blur: f32,
    pub spread: f32,
    pub color: Color,
}

/// How things move: `quick` for hover, press and colour; `standard` for opening, closing and
/// sliding to a choice; `gentle` for things appearing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    pub quick: Transition,
    pub standard: Transition,
    pub gentle: Transition,
}

/// Corner radii, logical pixels: every built-in widget reads these from `Theme::radii`, so an
/// app can tune its geometry from sharp (`Radii::sharp`) to Swiss (`Radii::swiss`, the default)
/// to soft (`Radii::soft`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Radii {
    /// Chips, small buttons, inline code, compact controls.
    pub small: f32,
    /// Buttons, fields, panels, popups, rows.
    pub medium: f32,
    /// Cards, modals, dialogs.
    pub large: f32,
}

impl Radii {
    /// Crisp architectural Swiss defaults (4 / 6 / 8 px).
    pub const fn swiss() -> Radii {
        Radii { small: radius::SMALL, medium: radius::MEDIUM, large: radius::LARGE }
    }

    /// Ultra-sharp technical geometry (2 / 4 / 6 px).
    pub const fn sharp() -> Radii {
        Radii { small: 2.0, medium: 4.0, large: 6.0 }
    }

    /// Softer, rounded geometry (6 / 10 / 14 px).
    pub const fn soft() -> Radii {
        Radii { small: 6.0, medium: 10.0, large: 14.0 }
    }
}

impl Default for Radii {
    fn default() -> Radii {
        Radii::swiss()
    }
}

/// How `toggle` switches are sized and shaped.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToggleStyle {
    /// Track width, logical pixels.
    pub width: f32,
    /// Track height, logical pixels.
    pub height: f32,
    /// Sliding knob side length, logical pixels.
    pub knob: f32,
    /// Inset between track edge and knob, logical pixels.
    pub inset: f32,
    /// Corner radius of the track (`radius::FULL` for a pill, `4.0` for a mechanical switch).
    pub track_radius: f32,
    /// Corner radius of the knob (`radius::FULL` for round, `2.0` for square-rounded).
    pub knob_radius: f32,
    /// Border width around the track (`0.0` for flat fill, `1.0` for a crisp hairline).
    pub border: f32,
    /// Track background when off (`None` uses `theme.sunken` when bordered, else `theme.border_strong`).
    pub off_track: Option<Color>,
    /// Whether the knob casts `theme.shadow_rest`.
    pub knob_shadow: bool,
}

impl ToggleStyle {
    /// Swiss mechanical switch (36×20 px, 4 px bordered track, 2 px square-rounded knob).
    pub const fn mechanical() -> ToggleStyle {
        ToggleStyle {
            width: 36.0,
            height: 20.0,
            knob: 16.0,
            inset: 2.0,
            track_radius: 4.0,
            knob_radius: 2.0,
            border: 1.0,
            off_track: None,
            knob_shadow: false,
        }
    }

    /// Classic rounded pill toggle (36×20 px, full pill track and circular knob with shadow).
    pub const fn pill() -> ToggleStyle {
        ToggleStyle {
            width: 36.0,
            height: 20.0,
            knob: 16.0,
            inset: 2.0,
            track_radius: radius::FULL,
            knob_radius: radius::FULL,
            border: 0.0,
            off_track: None,
            knob_shadow: true,
        }
    }
}

impl Default for ToggleStyle {
    fn default() -> ToggleStyle {
        ToggleStyle::mechanical()
    }
}

/// How pop-up menus (`menu`, `context_menu`, `select`) are shaped and spaced.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MenuStyle {
    /// Minimum height of each item row, logical pixels.
    pub row_height: f32,
    /// Horizontal padding inside each item row, logical pixels.
    pub row_padding_x: f32,
    /// Outer corner radius of the menu popup (`None` uses `theme.radii.medium`).
    pub radius: Option<f32>,
    /// Show a 2 px left accent bar on checked items.
    pub checked_accent_bar: bool,
    /// Show a subtle neutral fill behind checked items at rest.
    pub checked_fill: bool,
}

impl MenuStyle {
    /// Compact architectural menu (28 px rows, 2 px left accent bar on checked items).
    pub const fn compact() -> MenuStyle {
        MenuStyle { row_height: 28.0, row_padding_x: 10.0, radius: None, checked_accent_bar: true, checked_fill: true }
    }

    /// Spacious classic menu (36 px rows, no left accent bar).
    pub const fn spacious() -> MenuStyle {
        MenuStyle { row_height: 36.0, row_padding_x: space::M, radius: None, checked_accent_bar: false, checked_fill: false }
    }
}

impl Default for MenuStyle {
    fn default() -> MenuStyle {
        MenuStyle::compact()
    }
}

/// Default heights, borders and corner geometry for buttons, inputs, chips and popups.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Controls {
    /// Standard labelled button height, logical pixels.
    pub button_height: f32,
    /// Small button height, logical pixels.
    pub button_small_height: f32,
    /// Standard square icon button side length, logical pixels.
    pub icon_button_height: f32,
    /// Single-line text input height, logical pixels.
    pub field_height: f32,
    /// Border width on neutral buttons, fields, cards and popups.
    pub border: f32,
    /// Use `theme.border_strong` on popup cards (false uses `theme.border`).
    pub strong_popup_border: bool,
    /// Corner radius for `chip` (`None` uses `theme.radii.small`; `Some(radius::FULL)` for pill chips).
    pub chip_radius: Option<f32>,
}

impl Controls {
    /// Crisp Swiss control geometry (32 px buttons/fields, strong popup borders, compact chips).
    pub const fn swiss() -> Controls {
        Controls { button_height: 32.0, button_small_height: 28.0, icon_button_height: 36.0, field_height: 32.0, border: 1.0, strong_popup_border: true, chip_radius: None }
    }

    /// Softer, taller control geometry (36 px buttons/fields, subtle popup borders, pill chips).
    pub const fn soft() -> Controls {
        Controls { button_height: 36.0, button_small_height: 28.0, icon_button_height: 36.0, field_height: 36.0, border: 1.0, strong_popup_border: false, chip_radius: Some(radius::FULL) }
    }
}

impl Default for Controls {
    fn default() -> Controls {
        Controls::swiss()
    }
}

/// The design values.
#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub dark: bool,
    /// Font families; empty: the generic sans-serif or monospace.
    pub ui_font: String,
    pub mono_font: String,
    /// The window.
    pub canvas: Color,
    /// Cards and panels.
    pub surface: Color,
    /// Set into the canvas: the agent's work, code.
    pub sunken: Color,
    /// Popups.
    pub raised: Color,
    pub border: Color,
    pub border_strong: Color,
    pub text: Color,
    pub text_dim: Color,
    pub text_faint: Color,
    pub accent: Color,
    /// Text and icons on the accent.
    pub on_accent: Color,
    /// The accent, faint: selection and tints.
    pub accent_soft: Color,
    pub positive: Color,
    pub negative: Color,
    pub warning: Color,
    pub link: Color,
    /// Behind inline code: a faint tint of the text, so it shows on any surface.
    pub code: Color,
    /// Laid over a surface while hovered and pressed (see `over`).
    pub hover: Color,
    pub pressed: Color,
    pub type_scale: TypeScale,
    /// Corner radii read by every built-in widget.
    pub radii: Radii,
    /// Size and shape of `toggle` switches.
    pub toggle: ToggleStyle,
    /// Spacing and accents of pop-up menus.
    pub menu: MenuStyle,
    /// Heights, borders and corner geometry of buttons, inputs, chips and popups.
    pub controls: Controls,
    /// Resting cards, and floating popups.
    pub shadow_rest: Shadow,
    pub shadow_float: Shadow,
    pub motion: Motion,
    /// How far a notch of the mouse wheel scrolls, logical pixels: Plasma's lines a notch
    /// (`WheelScrollLines`, 3 unless set) of Qt's 20 px.
    pub wheel_step: f32,
    /// How long the caret shows, then hides, while it blinks (Plasma's `CursorBlinkRate`, half
    /// of it; 500 ms otherwise). Zero: it doesn't blink.
    pub caret_blink: Duration,
    /// After this long without typing or moving it, the caret stops blinking and stays lit (10 s,
    /// as Qt and GTK do).
    pub caret_rest: Duration,
    /// The ring around a view that has the keyboard focus from Tab (a button, a row).
    pub focus_ring: Color,
    /// Animations off (Plasma's `AnimationDurationFactor=0`): animated values go to their targets
    /// at once and spinners stand still. Set it to override what Plasma says.
    pub reduced_motion: bool,
    /// The accent as given, before it was fitted to the mode.
    given_accent: Color,
}

/// A line of a wheel's scrolling, as Qt's scroll areas take it.
const WHEEL_LINE: f32 = 20.0;
/// Plasma's lines a notch, unless set.
const WHEEL_LINES: u32 = 3;

/// Without Plasma's: a blue accent, dark, the generic families.
const DEFAULT_ACCENT: u32 = 0x3b82f6;
/// Without Plasma's: Qt's default flash time, 1 s, shown half of it.
const CARET_BLINK: Duration = Duration::from_millis(500);

impl Default for Theme {
    fn default() -> Theme {
        Theme::new(rgb(DEFAULT_ACCENT), true, "", "")
    }
}

/// Lightness of the neutral roles: canvas, sunken, surface, raised, border, border_strong,
/// text, text_dim, text_faint.
const DARK_STEPS: [f32; 9] = [0.18, 0.155, 0.215, 0.265, 0.30, 0.38, 0.93, 0.72, 0.55];
const LIGHT_STEPS: [f32; 9] = [0.985, 0.955, 1.0, 1.0, 0.90, 0.82, 0.22, 0.45, 0.60];
const NEUTRAL_CHROMA: f32 = 0.012;

impl Theme {
    /// The values for `accent`, in dark or light, with these font families ("" for generic).
    pub fn new(accent: Color, dark: bool, ui_font: &str, mono_font: &str) -> Theme {
        let (_, ac, ah) = to_oklch(accent);
        let steps = if dark { DARK_STEPS } else { LIGHT_STEPS };
        let neutral = |l: f32| oklch(l, NEUTRAL_CHROMA, ah);
        let canvas = neutral(steps[0]);
        let text = neutral(steps[6]);
        // The accent reads against the canvas: lighter in the dark, darker in the light, as
        // little as that takes.
        let fitted = fit_contrast(accent, canvas, if dark { 3.0 } else { 3.2 });
        let white = [1.0, 1.0, 1.0, 1.0];
        let on_accent = if contrast(canvas, fitted) >= contrast(white, fitted) { canvas } else { white };
        let status = |h: f32| fit_contrast(oklch(if dark { 0.75 } else { 0.52 }, 0.15, h), canvas, 3.0);
        let text_dim = neutral(steps[7]);
        let link = fit_contrast(oklch(to_oklch(text_dim).0, ac.min(0.15), ah), canvas, 4.5);
        let alpha = |c: Color, a: f32| [c[0], c[1], c[2], a];
        let black = [0.0, 0.0, 0.0, 1.0];
        let shadow = |dy: f32, blur: f32, a: f32| Shadow { offset: (0.0, dy), blur, spread: 0.0, color: alpha(black, a) };
        let ts = |size, line| TypeSize { size, line };
        Theme {
            dark,
            ui_font: ui_font.to_owned(),
            mono_font: mono_font.to_owned(),
            canvas,
            sunken: neutral(steps[1]),
            surface: neutral(steps[2]),
            raised: neutral(steps[3]),
            border: neutral(steps[4]),
            border_strong: neutral(steps[5]),
            text,
            text_dim,
            text_faint: neutral(steps[8]),
            accent: fitted,
            on_accent,
            accent_soft: alpha(fitted, if dark { 0.22 } else { 0.16 }),
            positive: status(145.0),
            negative: status(25.0),
            warning: status(75.0),
            link,
            code: alpha(text, if dark { 0.09 } else { 0.07 }),
            hover: alpha(text, 0.06),
            pressed: alpha(text, 0.10),
            type_scale: TypeScale { caption: ts(12.0, 16.0), small: ts(13.0, 20.0), body: ts(15.0, 24.0), title: ts(18.0, 24.0), heading: ts(22.0, 28.0) },
            radii: Radii::default(),
            toggle: ToggleStyle::default(),
            menu: MenuStyle::default(),
            controls: Controls::default(),
            shadow_rest: if dark { shadow(1.0, 3.0, 0.5) } else { shadow(1.0, 2.0, 0.10) },
            shadow_float: if dark { shadow(10.0, 16.0, 0.6) } else { shadow(8.0, 14.0, 0.16) },
            motion: Motion {
                quick: Transition::tween(120, Ease::Out),
                standard: Transition::Spring { response: 0.3, damping: 1.0 },
                gentle: Transition::Spring { response: 0.45, damping: 0.8 },
            },
            wheel_step: WHEEL_LINES as f32 * WHEEL_LINE,
            caret_blink: CARET_BLINK,
            caret_rest: Duration::from_secs(10),
            focus_ring: fitted,
            reduced_motion: false,
            given_accent: accent,
        }
    }

    /// The values Plasma's settings ask for (`kdeglobals`), or the defaults where it says nothing.
    pub fn plasma() -> Theme {
        let path = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .map(|d| d.join("kdeglobals"));
        let text = path.and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
        Theme::from_plasma_text(&text)
    }

    pub(crate) fn from_plasma_text(text: &str) -> Theme {
        let p = parse_kdeglobals(text);
        let dark = p.window.is_none_or(|w| luminance(w) < 0.5);
        let theme = Theme::new(p.accent.unwrap_or(rgb(DEFAULT_ACCENT)), dark, p.font.as_deref().unwrap_or(""), p.fixed.as_deref().unwrap_or("")).reduced_motion(p.reduced_motion);
        // Qt's flash time is a whole blink, shown and hidden, within 200 ms and 2 s; 0 is steady.
        let blink = p.blink.map_or(CARET_BLINK, |ms| if ms <= 0 { Duration::ZERO } else { Duration::from_millis(ms.clamp(200, 2000) as u64 / 2) });
        Theme { caret_blink: blink, wheel_step: p.wheel_lines.unwrap_or(WHEEL_LINES) as f32 * WHEEL_LINE, ..theme }
    }

    /// The same accent, fonts and geometry, light.
    pub fn light(self) -> Theme {
        Theme {
            caret_blink: self.caret_blink,
            caret_rest: self.caret_rest,
            wheel_step: self.wheel_step,
            radii: self.radii,
            toggle: self.toggle,
            menu: self.menu,
            controls: self.controls,
            ..Theme::new(self.given_accent, false, &self.ui_font, &self.mono_font).reduced_motion(self.reduced_motion)
        }
    }

    /// The same accent, fonts and geometry, dark.
    pub fn dark(self) -> Theme {
        Theme {
            caret_blink: self.caret_blink,
            caret_rest: self.caret_rest,
            wheel_step: self.wheel_step,
            radii: self.radii,
            toggle: self.toggle,
            menu: self.menu,
            controls: self.controls,
            ..Theme::new(self.given_accent, true, &self.ui_font, &self.mono_font).reduced_motion(self.reduced_motion)
        }
    }

    /// With animations off, or on, whatever Plasma says (an app's own setting).
    pub fn reduced_motion(mut self, on: bool) -> Theme {
        self.reduced_motion = on;
        self
    }

    /// Sets the corner radii used across every built-in widget.
    pub fn radii(mut self, radii: Radii) -> Theme {
        self.radii = radii;
        self
    }

    /// Sets the `toggle` switch geometry.
    pub fn toggle(mut self, toggle: ToggleStyle) -> Theme {
        self.toggle = toggle;
        self
    }

    /// Sets pop-up menu density and accents.
    pub fn menu(mut self, menu: MenuStyle) -> Theme {
        self.menu = menu;
        self
    }

    /// Sets button, input, chip and popup geometry.
    pub fn controls(mut self, controls: Controls) -> Theme {
        self.controls = controls;
        self
    }

    /// Applies the softer, rounded widget preset (6/10/14 px radii, pill toggles, spacious menus).
    pub fn soft(mut self) -> Theme {
        self.radii = Radii::soft();
        self.toggle = ToggleStyle::pill();
        self.menu = MenuStyle::spacious();
        self.controls = Controls::soft();
        self
    }
}

/// What `kdeglobals` says that zax uses.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Plasma {
    pub accent: Option<Color>,
    pub window: Option<Color>,
    pub font: Option<String>,
    pub fixed: Option<String>,
    pub wheel_lines: Option<u32>,
    /// `[KDE] CursorBlinkRate`: a whole blink, ms (what Plasma hands Qt as its flash time).
    pub blink: Option<i32>,
    /// `[KDE] AnimationDurationFactor=0`: animations off.
    pub reduced_motion: bool,
}

pub(crate) fn parse_kdeglobals(text: &str) -> Plasma {
    let mut section = "";
    let (mut accent, mut selection) = (None, None);
    let mut p = Plasma::default();
    for line in text.lines() {
        let line = line.trim();
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name;
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let (key, value) = (key.trim(), value.trim());
        match (section, key) {
            ("General", "AccentColor") => accent = parse_color(value),
            ("Colors:Selection", "BackgroundNormal") => selection = parse_color(value),
            ("Colors:Window", "BackgroundNormal") => p.window = parse_color(value),
            ("General", "font") => p.font = family(value),
            ("General", "fixed") => p.fixed = family(value),
            ("KDE", "WheelScrollLines") => p.wheel_lines = value.parse().ok().filter(|&n| n > 0),
            ("KDE", "CursorBlinkRate") => p.blink = value.parse().ok(),
            ("KDE", "AnimationDurationFactor") => p.reduced_motion = value.parse::<f32>().is_ok_and(|f| f <= 0.0),
            _ => {}
        }
    }
    p.accent = accent.or(selection);
    p
}

/// `r,g,b` or `r,g,b,a`, 0–255.
fn parse_color(v: &str) -> Option<Color> {
    let parts: Vec<u8> = v.split(',').map(|s| s.trim().parse().ok()).collect::<Option<_>>()?;
    let c = |i: usize| parts[i] as f32 / 255.0;
    match parts.len() {
        3 => Some([c(0), c(1), c(2), 1.0]),
        4 => Some([c(0), c(1), c(2), c(3)]),
        _ => None,
    }
}

/// The family of a Qt font string: its first field.
fn family(v: &str) -> Option<String> {
    let f = v.split(',').next()?.trim();
    (!f.is_empty()).then(|| f.to_owned())
}

/// `overlay` laid over `base`: an opaque result if `base` was.
pub fn over(base: Color, overlay: Color) -> Color {
    let a = overlay[3];
    let mix = |i: usize| base[i] * (1.0 - a) + overlay[i] * a;
    [mix(0), mix(1), mix(2), base[3] + a * (1.0 - base[3])]
}

// OKLCH (Björn Ottosson's OKLab, in polar form).

fn linear_to_oklab(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    (
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    )
}

fn oklab_to_linear(l: f32, a: f32, b: f32) -> (f32, f32, f32) {
    let l_ = (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m_ = (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s_ = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    (
        4.076_741_7 * l_ - 3.307_711_6 * m_ + 0.230_969_94 * s_,
        -1.268_438 * l_ + 2.609_757_4 * m_ - 0.341_319_38 * s_,
        -0.004_196_086_3 * l_ - 0.703_418_6 * m_ + 1.707_614_7 * s_,
    )
}

/// A colour from OKLCH: lightness 0–1, chroma, hue in degrees. A chroma the sRGB gamut can't
/// show at that lightness and hue is lowered until it can.
pub fn oklch(l: f32, c: f32, h: f32) -> Color {
    let rad = h.to_radians();
    let at = |c: f32| oklab_to_linear(l, c * rad.cos(), c * rad.sin());
    let inside = |(r, g, b): (f32, f32, f32)| [r, g, b].iter().all(|v| (-1e-4..=1.0 + 1e-4).contains(v));
    let (mut lo, mut hi) = (0.0f32, c);
    if !inside(at(c)) {
        for _ in 0..24 {
            let mid = (lo + hi) / 2.0;
            if inside(at(mid)) { lo = mid } else { hi = mid }
        }
        hi = lo;
    }
    let (r, g, b) = at(hi);
    [to_srgb(r), to_srgb(g), to_srgb(b), 1.0]
}

/// A colour's OKLCH: lightness, chroma, hue in degrees (0 to 360).
pub fn to_oklch(c: Color) -> (f32, f32, f32) {
    let (l, a, b) = linear_to_oklab(to_linear(c[0]), to_linear(c[1]), to_linear(c[2]));
    let h = b.atan2(a).to_degrees();
    (l, a.hypot(b), if h < 0.0 { h + 360.0 } else { h })
}

/// WCAG relative luminance.
fn luminance(c: Color) -> f32 {
    0.2126 * to_linear(c[0]) + 0.7152 * to_linear(c[1]) + 0.0722 * to_linear(c[2])
}

/// The WCAG contrast ratio of two opaque colours, 1 to 21.
pub fn contrast(a: Color, b: Color) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// `c`, its lightness moved away from `against`'s as little as gives `ratio`; hue kept.
fn fit_contrast(c: Color, against: Color, ratio: f32) -> Color {
    if contrast(c, against) >= ratio {
        return c;
    }
    let (l, ch, h) = to_oklch(c);
    let up = luminance(against) < 0.18;
    let (mut lo, mut hi) = if up { (l, 1.0) } else { (0.0, l) };
    for _ in 0..24 {
        let mid = (lo + hi) / 2.0;
        let ok = contrast(oklch(mid, ch, h), against) >= ratio;
        // Keep the bound that passes, and move toward the original lightness.
        match (up, ok) {
            (true, true) | (false, false) => hi = mid,
            _ => lo = mid,
        }
    }
    oklch(if up { hi } else { lo }, ch, h)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::rgb;

    fn close(a: f32, b: f32, eps: f32) -> bool {
        (a - b).abs() <= eps
    }

    #[test]
    fn oklch_round_trips() {
        let (l, c, h) = to_oklch(oklch(0.7, 0.1, 40.0));
        assert!(close(l, 0.7, 1e-3) && close(c, 0.1, 1e-3) && close(h, 40.0, 0.1), "{l} {c} {h}");
        let (l, c, _) = to_oklch([1.0, 1.0, 1.0, 1.0]);
        assert!(close(l, 1.0, 1e-3) && c < 1e-3, "{l} {c}");
    }

    const SAMPLE: &str = "\
[Colors:Selection]
BackgroundAlternate=254,128,25
BackgroundNormal=254,128,25
ForegroundNormal=29,32,33

[Colors:Window]
BackgroundAlternate=29,32,33
BackgroundNormal=29,32,33
ForegroundNormal=235,219,178

[General]
ColorScheme=GruvboxDarkReadable
fixed=JetBrainsMonoNL Nerd Font Mono,10,-1,5,400,0,0,0,0,0,0,0,0,0,0,1
font=Ubuntu Sans,10,-1,5,400,0,0,0,0,0,0,0,0,0,0,1
";

    #[test]
    fn kdeglobals_gives_accent_mode_and_fonts() {
        let t = Theme::from_plasma_text(SAMPLE);
        assert_eq!(t.accent, [254.0 / 255.0, 128.0 / 255.0, 25.0 / 255.0, 1.0]);
        assert!(t.dark);
        assert_eq!(t.ui_font, "Ubuntu Sans");
        assert_eq!(t.mono_font, "JetBrainsMonoNL Nerd Font Mono");
        let with_accent = SAMPLE.replace("[General]\n", "[General]\nAccentColor=1,2,3\n");
        assert_eq!(parse_kdeglobals(&with_accent).accent, Some([1.0 / 255.0, 2.0 / 255.0, 3.0 / 255.0, 1.0]));
        let light = SAMPLE.replace("BackgroundNormal=29,32,33", "BackgroundNormal=239,240,241");
        assert!(!Theme::from_plasma_text(&light).dark);
    }

    #[test]
    fn kdeglobals_gives_the_wheel_step_in_qt_lines() {
        assert_eq!(Theme::from_plasma_text(SAMPLE).wheel_step, 60.0, "3 lines of 20 px unless set");
        let five = format!("{SAMPLE}\n[KDE]\nWheelScrollLines=5\n");
        let t = Theme::from_plasma_text(&five);
        assert_eq!(t.wheel_step, 100.0);
        assert_eq!(t.light().wheel_step, 100.0, "kept in the other mode");
        assert_eq!(Theme::from_plasma_text("[KDE]\nWheelScrollLines=0\n").wheel_step, 60.0);
    }

    #[test]
    fn kdeglobals_gives_the_caret_blink() {
        assert_eq!(Theme::from_plasma_text(SAMPLE).caret_blink, Duration::from_millis(500), "unsaid: Qt's 1 s");
        let blink = |rate: &str| Theme::from_plasma_text(&format!("{SAMPLE}\n[KDE]\nCursorBlinkRate={rate}\n")).caret_blink;
        assert_eq!(blink("1200"), Duration::from_millis(600));
        assert_eq!(blink("0"), Duration::ZERO, "steady");
        assert_eq!(blink("50"), Duration::from_millis(100), "at least 200 ms a blink");
        assert_eq!(Theme::from_plasma_text(&format!("{SAMPLE}\n[KDE]\nCursorBlinkRate=1200\n")).light().caret_blink, Duration::from_millis(600));
    }

    #[test]
    fn broken_kdeglobals_falls_back() {
        let default = Theme::default();
        for text in ["", "garbage\n[General]\nAccentColor=12,13", "[Colors:Window]\nBackgroundNormal=x", "[General]\nfont=\n"] {
            let t = Theme::from_plasma_text(text);
            assert_eq!(t.accent, default.accent, "{text:?}");
            assert!(t.dark, "{text:?}");
            assert_eq!(t.ui_font, "", "{text:?}");
            assert_eq!(t.mono_font, "", "{text:?}");
        }
    }

    #[test]
    fn text_roles_contrast_on_canvas() {
        for accent in [rgb(0x3b82f6), rgb(0xfe8019), rgb(0xfabd2f)] {
            for dark in [true, false] {
                let t = Theme::new(accent, dark, "", "");
                let what = format!("accent {accent:?} dark {dark}");
                assert!(contrast(t.text, t.canvas) >= 7.0, "text {what}");
                assert!(contrast(t.text_dim, t.canvas) >= 4.5, "text_dim {what}");
                assert!(contrast(t.text_faint, t.canvas) >= 3.0, "text_faint {what}");
                assert!(contrast(t.on_accent, t.accent) >= 3.0, "on_accent {what}");
                assert!(contrast(t.accent, t.canvas) >= 3.0, "accent {what}");
                for (name, c) in [("positive", t.positive), ("negative", t.negative), ("warning", t.warning), ("link", t.link)] {
                    assert!(contrast(c, t.canvas) >= 3.0, "{name} {what}");
                }
            }
        }
    }

    #[test]
    fn neutrals_lean_toward_the_accent() {
        let accent = rgb(0xfe8019);
        let (_, _, ha) = to_oklch(accent);
        for dark in [true, false] {
            let t = Theme::new(accent, dark, "", "");
            // A white surface (light mode) has no hue to lean.
            let tinted = if dark { vec![t.canvas, t.surface, t.sunken] } else { vec![t.canvas, t.sunken] };
            for c in tinted {
                let (_, chroma, h) = to_oklch(c);
                let diff = ((h - ha + 540.0) % 360.0 - 180.0).abs();
                assert!(chroma > 0.004 && diff < 5.0, "dark {dark}: hue {h} vs {ha}, chroma {chroma}");
            }
        }
    }

    #[test]
    fn surfaces_step_lighter_as_they_rise_in_the_dark() {
        let t = Theme::new(rgb(0xfe8019), true, "", "");
        let l = |c| to_oklch(c).0;
        assert!(l(t.sunken) < l(t.canvas) && l(t.canvas) < l(t.surface) && l(t.surface) < l(t.raised));
    }

    #[test]
    fn the_rhythm_is_four() {
        for v in [space::XS, space::S, space::M, space::L, space::XL, space::XXL] {
            assert_eq!(v % 4.0, 0.0, "{v}");
        }
        // The spec fixes the radii off the grid: corners, not spacing.
        assert_eq!((radius::SMALL, radius::MEDIUM, radius::LARGE), (4.0, 6.0, 8.0));
        let ts = Theme::default().type_scale;
        assert_eq!(ts.heading_step(15.0, 1), Some(ts.heading));
        assert_eq!(ts.heading_step(15.0, 2), Some(ts.title));
        assert_eq!(ts.heading_step(15.0, 3), None);
        assert_eq!(ts.line_for(13.0), Some(20.0));
        let ts = Theme::default().type_scale;
        let sizes: Vec<(f32, f32)> = [ts.caption, ts.small, ts.body, ts.title, ts.heading].iter().map(|t| (t.size, t.line)).collect();
        assert_eq!(sizes, [(12.0, 16.0), (13.0, 20.0), (15.0, 24.0), (18.0, 24.0), (22.0, 28.0)]);
    }

    #[test]
    fn overlays_blend_over_their_base() {
        let base = [0.0, 0.0, 0.0, 1.0];
        let c = over(base, [1.0, 1.0, 1.0, 0.5]);
        assert!(close(c[0], 0.5, 1e-6) && c[3] == 1.0);
    }
}
