//! The shared utility language on Slint (`packages/design/README.md` section 4.3): the `ui` and `class` strings a
//! component passes to `Ui.box` and `Ui.text`, resolved to the lengths and colours the window draws.
//!
//! Every table comes from `rimelight_design::ui_data`, generated from `spec/utilities.json` and the component themes. A
//! class is split into its modifiers and its utility. The utility is matched against `PATTERNS` (the longest prefix
//! first, then the keyword patterns), its value against the `SCALE_*` and `COLOUR_*` tables, and its conflict group is
//! the pattern's `group`. The merge uses `GROUP_OVERRIDES`.
//!
//! A component asks for one slot of its theme. Its classes apply in this order: the theme's base classes for the slot,
//! the chosen variants, the matching compound variants, then the caller's `extra` classes. Within one modifier set a
//! later class wins its conflict group, and a later class removes the earlier classes of the groups it overrides (`p-4`
//! removes an earlier `px-2`). A class with more modifiers (`hover:`, `md:`, `group-hover:`) applies after a plain one,
//! as on the web. A trailing `!` makes a class win over every other.
//!
//! Parsing runs once per `(component, slot, variants, extra)` and is cached per thread. A state change costs one cached
//! lookup and a fold over the parsed rules. A class that the table marks web-only is skipped silently in release builds
//! and logged once in debug builds, as is a class the table does not know.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use rimelight_design::Rgba;
use rimelight_design::tokens::ROLES;
use rimelight_design::ui_data::{
    COLOUR_BARE_SHADE, COLOUR_INTENTS, COLOUR_KEYWORDS, COLOUR_PALETTES, COLOUR_ROLES, FontSize,
    GROUP_OVERRIDES, GROUP_PREFIX, KEYWORDS, Keyword, MODIFIERS, PATTERNS, Pattern,
    SCALE_ALIGN_ITEMS, SCALE_ALIGN_SELF, SCALE_BLEND_MODE, SCALE_BLUR, SCALE_BORDER_WIDTH,
    SCALE_CONTAINER, SCALE_CONTROL_SIZE, SCALE_CURSOR, SCALE_DECORATION, SCALE_DURATION,
    SCALE_EASE, SCALE_FONT_FAMILY, SCALE_FONT_SIZE, SCALE_FONT_WEIGHT, SCALE_GROW_SHRINK,
    SCALE_HEADER_SIZE, SCALE_JUSTIFY, SCALE_LEADING, SCALE_LINE_CLAMP, SCALE_OPACITY, SCALE_ORDER,
    SCALE_OUTLINE_OFFSET, SCALE_OUTLINE_WIDTH, SCALE_OVERFLOW_AXIS, SCALE_RADIUS, SCALE_RING_WIDTH,
    SCALE_ROTATE, SCALE_SCALE, SCALE_SHADOW, SCALE_SPACING, SCALE_STROKE_WIDTH, SCALE_TRACKING,
    SCALE_TRANSLATE, SCALE_TYPE_STYLE, SCALE_Z_INDEX, STATES, ShadowLayer, THEMES, TONE, Theme,
    Tone, TypeStyle, Value,
};
use slint::Color;

mod palette;

use palette::RAMPS;

/// A colour as (light, dark). The fold picks one by `Env::dark`.
type Pair = (Color, Color);

// ---------------------------------------------------------------------------------------------------------------------
// Public types
// ---------------------------------------------------------------------------------------------------------------------

/// The interaction and data states of a component: one bit per `STATES` entry, in table order. The generated `UiState`
/// struct has the same order, so [`State::from_flags`] takes its fields in that order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct State {
    bits: u64,
}

const _: () = assert!(STATES.len() <= 64, "the state set must fit in the bit mask");

impl State {
    /// One flag per `STATES` entry, in table order. Extra flags are ignored.
    pub fn from_flags(flags: &[bool]) -> Self {
        let bits = flags
            .iter()
            .take(STATES.len())
            .enumerate()
            .fold(
                0u64,
                |bits, (index, on)| if *on { bits | (1u64 << index) } else { bits },
            );
        Self { bits }
    }
}

/// The window environment: the theme (`dark:`), the interface zoom and text scale (every length and font size), the
/// viewport width (`sm:` to `xl:`) and the reduced-motion flag (`motion-reduce:`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Env {
    pub dark: bool,
    pub zoom: f32,
    pub text_scale: f32,
    pub viewport_width: f32,
    pub reduced_motion: bool,
}

impl Default for Env {
    fn default() -> Self {
        Self {
            dark: false,
            zoom: 1.0,
            text_scale: 1.0,
            viewport_width: 1280.0,
            reduced_motion: false,
        }
    }
}

/// Where a child sits along an axis of its box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
    Stretch,
    SpaceBetween,
    SpaceAround,
    SpaceEvenly,
}

/// Whether text wraps at the box edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wrap {
    NoWrap,
    WordWrap,
}

/// What happens to text that does not fit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Overflow {
    Clip,
    Elide,
}

/// Horizontal alignment of text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

/// The resolved look of a box. Lengths are logical pixels already multiplied by the zoom. A length of 0 in `width`,
/// `height`, `min-*` and `max-*` means not set; a fraction (`w-1/2`) is in `width_fraction` and `fill_*` is `w-full`.
///
/// The Slint `BoxStyle` mirrors these fields (`ui_wire.rs` maps them), except the `transition_*` fields: they are read as
/// data by a component that animates, since Slint animates through its own `animate` blocks.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxStyle {
    pub background: Color,
    pub border_color: Color,
    /// The widest border side (the Slint `border-width`).
    pub border_width: f32,
    /// Top, right, bottom, left.
    pub border_sides: [f32; 4],
    pub radius_top_left: f32,
    pub radius_top_right: f32,
    pub radius_bottom_left: f32,
    pub radius_bottom_right: f32,
    pub padding_left: f32,
    pub padding_top: f32,
    pub padding_right: f32,
    pub padding_bottom: f32,
    /// Top, right, bottom, left. Negative values are allowed.
    pub margin: [f32; 4],
    /// The gap between children (`gap-*` and `space-*`; the last one wins).
    pub spacing: f32,
    pub fill_width: bool,
    pub fill_height: bool,
    pub width: f32,
    pub height: f32,
    /// A fraction of the parent width or height (`w-1/2` is 0.5); 0 when not set.
    pub width_fraction: f32,
    pub height_fraction: f32,
    pub min_width: f32,
    pub min_height: f32,
    pub max_width: f32,
    pub max_height: f32,
    /// Width over height (`aspect-video` is 16/9); 0 when not set.
    pub aspect_ratio: f32,
    pub outline_color: Color,
    pub outline_width: f32,
    pub outline_offset: f32,
    pub ring_offset_color: Color,
    pub shadow_color: Color,
    pub shadow_blur: f32,
    pub shadow_offset_y: f32,
    pub shadow_spread: f32,
    pub opacity: f32,
    pub visible: bool,
    pub alignment: Align,
    pub cross_alignment: Align,
    pub align_self: Option<Align>,
    /// `flex-col` and its reverse: the children run down.
    pub column: bool,
    pub flex_grow: f32,
    pub flex_shrink: f32,
    /// In px; 0 is `auto`.
    pub flex_basis: f32,
    /// A fraction of the parent (`basis-full` is 1.0); 0 when not set.
    pub flex_basis_fraction: f32,
    pub clip_x: bool,
    pub clip_y: bool,
    pub z_index: i32,
    pub pointer_events: bool,
    pub cursor: &'static str,
    /// Translation in px, and as a fraction of the box (`translate-x-full` is 1.0).
    pub translate: [f32; 2],
    pub translate_fraction: [f32; 2],
    pub scale: f32,
    /// Degrees, clockwise.
    pub rotate: f32,
    /// Fractions of the box, from the top left.
    pub transform_origin: [f32; 2],
    pub transition_property: &'static str,
    pub transition_ms: f32,
    pub transition_ease: [f32; 4],
    pub backdrop_blur: f32,
    pub fill: Color,
    pub stroke: Color,
    pub stroke_width: f32,
}

/// The resolved look of text: colour, size, weight, tracking, line height, wrap, overflow, transform and alignment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub color: Color,
    pub font_size: f32,
    pub font_weight: i32,
    pub letter_spacing: f32,
    pub line_height: f32,
    pub wrap: Wrap,
    pub overflow: Overflow,
    pub uppercase: bool,
    pub lowercase: bool,
    pub capitalize: bool,
    pub horizontal_alignment: TextAlign,
    pub visible: bool,
    pub font_family: &'static str,
    pub italic: bool,
    pub underline: bool,
    pub line_through: bool,
    /// The number of lines the text clamps to; 0 when not set.
    pub line_clamp: u32,
}

/// Resolves the box style of one theme slot of a component. `variants` is `"key=value key=value"`; missing keys take the
/// theme's default variants. `extra` is the caller's utility string for the slot. `root` is the state of the component's
/// root, which `group-<state>:` reads.
pub fn resolve_box(
    component: &str,
    slot: &str,
    variants: &str,
    extra: &str,
    state: &State,
    root: &State,
    env: &Env,
) -> BoxStyle {
    let rules = rules_for(component, slot, variants, extra, false);
    fold(&rules, state, root, env).finish().0
}

/// Resolves the text style of one theme slot of a component. The arguments are as for [`resolve_box`].
///
/// Text inherits from the theme's root slot, as CSS text properties inherit on the web: the root's theme classes come
/// first, then the slot's. Slint has no cascade, so a component passes the root's caller strings (`ui.root`, `class`)
/// in `extra` before the slot's own.
pub fn resolve_text(
    component: &str,
    slot: &str,
    variants: &str,
    extra: &str,
    state: &State,
    root: &State,
    env: &Env,
) -> TextStyle {
    let rules = rules_for(component, slot, variants, extra, true);
    fold(&rules, state, root, env).finish().1
}

/// The app-wide config (README 4.2): the same JSON shape the web reads from its `UIConfig`. An app passes the JSON string to
/// [`configure`] once at start.
#[derive(Debug, Clone, Default, serde::Deserialize)]
#[serde(default)]
pub struct AppConfig {
    /// `ui.<component>.<slot>`: utility classes for one slot of a component. They apply after the theme and before the
    /// caller's `ui` and `class` strings.
    pub ui: BTreeMap<String, BTreeMap<String, String>>,
    /// Icon aliases: a logical name to `set:name` (or a built-in name). Read by the markup's icons, not by the resolver.
    pub icons: BTreeMap<String, String>,
    /// Custom colour palettes, as the web's `colors` JSON. Read by the palette rules, not by the resolver.
    pub colors: BTreeMap<String, serde_json::Value>,
}

/// Why [`configure`] refused a config string.
#[derive(Debug)]
pub struct ConfigError(serde_json::Error);

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the app config is not valid JSON in the shared shape: {}",
            self.0
        )
    }
}

impl std::error::Error for ConfigError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.0)
    }
}

/// Sets the app config for this thread's resolver (the `ui` layer of the merge rule, README 4.3). `json` has the shape of
/// [`AppConfig`]. Unknown components and slots are ignored, with a debug log. The parsed rules are cached, so this clears the
/// cache: a slot resolved after the call sees the new config.
pub fn configure(json: &str) -> Result<(), ConfigError> {
    let mut config: AppConfig = serde_json::from_str(json).map_err(ConfigError)?;
    config.ui.retain(|component, _| {
        let known = THEMES.iter().any(|theme| same_name(theme.name, component));
        if !known {
            note_ignored(&format!(
                "app config component `{component}` is not a themed component"
            ));
        }
        known
    });
    for (component, slots) in &mut config.ui {
        let Some(theme) = THEMES.iter().find(|theme| same_name(theme.name, component)) else {
            continue;
        };
        slots.retain(|slot, _| {
            let known = theme.slots.iter().any(|name| same_name(name, slot));
            if !known {
                note_ignored(&format!(
                    "app config slot `{component}.{slot}` is not a slot of the theme"
                ));
            }
            known
        });
    }
    APP_CONFIG.with_borrow_mut(|app| *app = config);
    CACHE.with_borrow_mut(HashMap::clear);
    Ok(())
}

// ---------------------------------------------------------------------------------------------------------------------
// Constants of the utility language that the tables do not carry
// ---------------------------------------------------------------------------------------------------------------------

/// The default text size: the `text-sm` token (body, 14 px).
const TEXT_SM: f32 = 14.0;

// Side and corner masks for the per-side groups. The side bits are in `SIDE_BITS` order (top, right, bottom, left) and
// the corner bits in `CORNER_BITS` order (top left, top right, bottom right, bottom left).
const TOP: u8 = 1;
const RIGHT: u8 = 2;
const BOTTOM: u8 = 4;
const LEFT: u8 = 8;
const ALL_SIDES: u8 = 15;
const SIDE_BITS: [u8; 4] = [TOP, RIGHT, BOTTOM, LEFT];
const TOP_LEFT: u8 = 1;
const TOP_RIGHT: u8 = 2;
const BOTTOM_RIGHT: u8 = 4;
const BOTTOM_LEFT: u8 = 8;
const ALL_CORNERS: u8 = 15;
const CORNER_BITS: [u8; 4] = [TOP_LEFT, TOP_RIGHT, BOTTOM_RIGHT, BOTTOM_LEFT];

/// The suffix of a per-side group (`padding-x`, `margin-start`) and the sides it covers. LTR: start is left, end is right.
const SIDE_SUFFIXES: &[(&str, u8)] = &[
    ("", ALL_SIDES),
    ("-x", LEFT | RIGHT),
    ("-y", TOP | BOTTOM),
    ("-top", TOP),
    ("-right", RIGHT),
    ("-bottom", BOTTOM),
    ("-left", LEFT),
    ("-start", LEFT),
    ("-end", RIGHT),
];

/// The suffix of a radius group (`rounded-t`, `rounded-s`) and the corners it covers. LTR: start is left, end is right.
const CORNER_SUFFIXES: &[(&str, u8)] = &[
    ("", ALL_CORNERS),
    ("-t", TOP_LEFT | TOP_RIGHT),
    ("-r", TOP_RIGHT | BOTTOM_RIGHT),
    ("-b", BOTTOM_RIGHT | BOTTOM_LEFT),
    ("-l", TOP_LEFT | BOTTOM_LEFT),
    ("-s", TOP_LEFT | BOTTOM_LEFT),
    ("-e", TOP_RIGHT | BOTTOM_RIGHT),
    ("-tl", TOP_LEFT),
    ("-tr", TOP_RIGHT),
    ("-br", BOTTOM_RIGHT),
    ("-bl", BOTTOM_LEFT),
];

// ---------------------------------------------------------------------------------------------------------------------
// Parsed rules
// ---------------------------------------------------------------------------------------------------------------------

/// A parsed value. Lengths are in logical pixels before the zoom; the fold multiplies them.
#[derive(Clone, Copy)]
enum Val {
    Len(f32),
    Pct(f32),
    Num(f32),
    Em(f32),
    Ms(f32),
    Bezier([f32; 4]),
    Css(&'static str),
    Flag(bool),
    Origin([f32; 2]),
    Colour(Pair),
    Shadow(&'static [ShadowLayer]),
    Size(FontSize),
    Type(TypeStyle),
    Family(&'static [&'static str]),
}

/// The conditions of a rule: the state bits it needs on the part and on the root, the theme, reduced motion, the least
/// viewport width, and whether it is important (`!`).
#[derive(Clone, Copy, Default, PartialEq)]
struct Cond {
    part: u64,
    root: u64,
    dark: bool,
    reduced: bool,
    min_width: f32,
    important: bool,
}

/// One parsed class: its conditions, its conflict group and its value.
struct Rule {
    cond: Cond,
    group: &'static str,
    val: Val,
}

impl Rule {
    fn applies(&self, part: u64, root: u64, env: &Env) -> bool {
        (part & self.cond.part) == self.cond.part
            && (root & self.cond.root) == self.cond.root
            && (!self.cond.dark || env.dark)
            && (!self.cond.reduced || env.reduced_motion)
            && env.viewport_width >= self.cond.min_width
    }
}

/// Why a class is outside the shared subset. The resolver skips the class; the `.slint` check reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// `!` written before the utility. Importance is a suffix (`p-4!`).
    BangPrefix,
    /// A modifier that is in no table.
    UnknownModifier(String),
    /// A modifier the table marks web-only (`has-*`, `aria-<other>`, `data-[<other>]`, arbitrary selectors).
    WebModifier(String),
    /// A utility the table marks web-only, or a web-only arbitrary or variable form.
    WebOnly,
    /// A utility in no table.
    Unknown,
}

impl Problem {
    /// Whether the class is web-only (the table's `shared: false`), as opposed to unknown.
    fn is_web(&self) -> bool {
        matches!(self, Self::WebModifier(_) | Self::WebOnly)
    }
}

impl std::fmt::Display for Problem {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BangPrefix => f.write_str("`!` goes after the utility (`p-4!`), not before it"),
            Self::UnknownModifier(name) => write!(f, "unknown modifier `{name}`"),
            Self::WebModifier(name) => {
                write!(f, "web-only modifier `{name}` (not in the shared subset)")
            }
            Self::WebOnly => f.write_str("web-only utility (not in the shared subset)"),
            Self::Unknown => f.write_str("unknown utility"),
        }
    }
}

/// Checks one class token (no whitespace) against the shared subset: the same decisions the resolver makes.
/// `None` if the subset accepts it.
pub fn check_token(token: &str) -> Option<Problem> {
    parse_class(token, &Ctx { palette: None }).err()
}

/// The palette a class's tone and colour utilities read: the `color` variant, or the theme default.
#[derive(Clone, Copy)]
struct Ctx {
    palette: Option<&'static str>,
}

/// A value under a tone or colour utility with no palette: transparent, as an undefined CSS variable is.
fn transparent_pair() -> Pair {
    let colour = transparent();
    (colour, colour)
}

// ---------------------------------------------------------------------------------------------------------------------
// Parsing: a class into a rule
// ---------------------------------------------------------------------------------------------------------------------

/// Parses one class: its modifiers, its importance and its utility. The only classifier: the resolver and
/// [`check_token`] both read it.
fn parse_class(token: &str, ctx: &Ctx) -> Result<Rule, Problem> {
    if token.starts_with('!') {
        return Err(Problem::BangPrefix);
    }
    let (important, body) = match token.strip_suffix('!') {
        Some(rest) => (true, rest),
        None => (false, token),
    };
    let segments = split_top_level(body);
    let Some((utility, modifiers)) = segments.split_last() else {
        return Err(Problem::Unknown);
    };
    let mut cond = Cond {
        important,
        ..Cond::default()
    };
    // An unknown modifier ends the class at once; the first web-only modifier is reported if none is unknown.
    let mut web_modifier: Option<&str> = None;
    for modifier in modifiers {
        match apply_modifier(modifier, &mut cond) {
            ModOutcome::Ok => {}
            ModOutcome::Web => {
                if web_modifier.is_none() {
                    web_modifier = Some(*modifier);
                }
            }
            ModOutcome::Unknown => return Err(Problem::UnknownModifier((*modifier).to_owned())),
        }
    }
    if let Some(modifier) = web_modifier {
        return Err(Problem::WebModifier(modifier.to_owned()));
    }
    match parse_utility(utility, ctx) {
        Some((group, val)) => Ok(Rule { cond, group, val }),
        None => Err(web_or_unknown(utility)),
    }
}

/// Classifies a utility the table does not resolve: web-only when a web-only form or pattern claims it, else unknown.
fn web_or_unknown(utility: &str) -> Problem {
    if utility.contains('[') || is_variable_form(utility) || is_web_utility(utility) {
        Problem::WebOnly
    } else {
        Problem::Unknown
    }
}

/// The parenthesised variable form of a value, `max-w-(--rl-container)` (`x-(--name)`). The web reads it as a CSS
/// variable; the shared subset does not, so the class is web-only.
fn is_variable_form(utility: &str) -> bool {
    utility.ends_with(')') && utility.contains("-(--")
}

/// Splits on `:` outside brackets and parentheses, so an arbitrary selector such as `[&:not(:first-child)]` stays whole.
fn split_top_level(text: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0i32;
    let mut start = 0;
    for (index, ch) in text.char_indices() {
        match ch {
            '[' | '(' => depth += 1,
            ']' | ')' => depth -= 1,
            ':' if depth == 0 => {
                parts.push(&text[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&text[start..]);
    parts
}

/// How a modifier applies: as a condition, as web-only (the class is skipped), or unknown.
enum ModOutcome {
    Ok,
    Web,
    Unknown,
}

/// Adds one modifier to the conditions, from the `STATES`, `MODIFIERS` and `GROUP_PREFIX` tables.
fn apply_modifier(modifier: &str, cond: &mut Cond) -> ModOutcome {
    if modifier == "dark" {
        cond.dark = true;
        return ModOutcome::Ok;
    }
    if modifier == "motion-reduce" {
        cond.reduced = true;
        return ModOutcome::Ok;
    }
    if let Some(bit) = state_bit(modifier) {
        cond.part |= bit;
        return ModOutcome::Ok;
    }
    if let Some(bit) = modifier.strip_prefix(GROUP_PREFIX).and_then(state_bit) {
        cond.root |= bit;
        return ModOutcome::Ok;
    }
    if let Some(viewport) = MODIFIERS
        .iter()
        .find(|entry| entry.shared && entry.kind == "viewport" && entry.name == modifier)
    {
        cond.min_width = cond.min_width.max(viewport.min_width);
        return ModOutcome::Ok;
    }
    if MODIFIERS
        .iter()
        .any(|entry| !entry.shared && template_matches(entry.name, modifier))
    {
        return ModOutcome::Web;
    }
    ModOutcome::Unknown
}

/// The bit of a state name (`hover`, `focus-visible`) in `State`, or `None` if it is not a state.
fn state_bit(name: &str) -> Option<u64> {
    STATES
        .iter()
        .position(|state| state.name == name)
        .map(|index| 1u64 << index)
}

/// Whether a web modifier template (`has-*`, `data-[<other>]`, `[&...]`, `group/<name>`) matches a modifier.
fn template_matches(template: &str, modifier: &str) -> bool {
    match template.find(['<', '*']) {
        Some(index) => modifier.starts_with(&template[..index]) && modifier.len() > index,
        None if template.starts_with('[') => modifier.starts_with('['),
        None => template == modifier,
    }
}

/// Parses one utility (no modifiers, no `!`) into its conflict group and value. `None` if it is outside the shared set.
fn parse_utility(utility: &str, ctx: &Ctx) -> Option<(&'static str, Val)> {
    if let Some((tone, percent)) = tone_of(utility) {
        return Some((
            tone.group,
            Val::Colour(alpha(palette_at(ctx, tone.shade), percent)),
        ));
    }
    if let Some(pattern) = PATTERNS
        .iter()
        .find(|pattern| pattern.shared && pattern.keyword == utility)
    {
        let (_, keyword) = KEYWORDS.iter().find(|(name, _)| *name == utility)?;
        return keyword_val(keyword).map(|value| (pattern.group, value));
    }
    let (negative, body) = match utility.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, utility),
    };
    // The longest prefix first: `px-2` is the `px` pattern, not `p` with the value `x-2`.
    let mut candidates: Vec<&Pattern> = PATTERNS
        .iter()
        .filter(|pattern| {
            pattern.shared && pattern.keyword.is_empty() && !pattern.prefix.is_empty()
        })
        .collect();
    candidates.sort_by_key(|pattern| std::cmp::Reverse(pattern.prefix.len()));
    candidates.into_iter().find_map(|pattern| {
        if negative && !pattern.negative {
            return None;
        }
        let rest = body.strip_prefix(pattern.prefix)?.strip_prefix('-')?;
        let value = pattern_value(pattern, rest, negative, ctx)?;
        Some((pattern.group, value))
    })
}

/// The value of a prefixed utility: its `rest` after `prefix-`, against the pattern's scale or colour names.
fn pattern_value(pattern: &Pattern, rest: &str, negative: bool, ctx: &Ctx) -> Option<Val> {
    if pattern.kind == "colour" {
        return if negative {
            None
        } else {
            colour_val(rest, slot_of(pattern.group), ctx).map(Val::Colour)
        };
    }
    let value = if rest.starts_with('[') {
        arbitrary(rest)?
    } else if let Some(fraction) = fraction(rest) {
        fraction
    } else {
        entry_val(scale_entry(pattern.values, rest)?)
    };
    if negative { negate(value) } else { Some(value) }
}

/// `1/2`, `2/3`: a fraction of the parent, as a percentage.
fn fraction(rest: &str) -> Option<Val> {
    let (numerator, denominator) = rest.split_once('/')?;
    let (numerator, denominator) = (number(numerator)?, number(denominator)?);
    (denominator > 0.0).then_some(Val::Pct(numerator / denominator * 100.0))
}

/// A plain number: digits, a decimal point, and an optional leading minus.
fn number(text: &str) -> Option<f32> {
    if text.is_empty()
        || !text
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'.' || b == b'-')
    {
        return None;
    }
    text.parse().ok()
}

/// `[12px]`, `[1.5rem]`, `[50%]`, `[200ms]`, `[0.5]` and `[var(--rl-space-4)]`: an arbitrary value.
fn arbitrary(rest: &str) -> Option<Val> {
    let inner = rest.strip_prefix('[')?.strip_suffix(']')?;
    if let Some(var) = inner
        .strip_prefix("var(")
        .and_then(|value| value.strip_suffix(')'))
    {
        return var_length(var).map(Val::Len);
    }
    if let Some(px) = inner.strip_suffix("px") {
        return number(px).map(Val::Len);
    }
    // `rem` before `em`, since `1rem` also ends in `em`.
    if let Some(rem) = inner.strip_suffix("rem") {
        return number(rem).map(|value| Val::Len(value * 16.0));
    }
    if let Some(ms) = inner.strip_suffix("ms") {
        return number(ms).map(Val::Ms);
    }
    if let Some(em) = inner.strip_suffix("em") {
        return number(em).map(Val::Em);
    }
    if let Some(percent) = inner.strip_suffix('%') {
        return number(percent).map(Val::Pct);
    }
    number(inner).map(Val::Num)
}

/// A length token named through `var(--rl-...)`, read from the spacing, radius and control-size scales.
fn var_length(var: &str) -> Option<f32> {
    [
        ("--rl-space-", "spacing"),
        ("--rl-radius-", "radius"),
        ("--rl-size-", "controlSize"),
    ]
    .iter()
    .find_map(|(prefix, scale)| {
        let key = var.strip_prefix(*prefix)?;
        match scale_entry(scale, key)? {
            Entry::Value(Value::Px(px)) => Some(px),
            _ => None,
        }
    })
}

/// A tone utility (`bg-tone`, `text-tone-base`) and its alpha, from the `TONE` table.
fn tone_of(utility: &str) -> Option<(&'static Tone, u32)> {
    let (base, percent) = split_alpha(utility)?;
    TONE.iter()
        .find(|tone| tone.utility == base)
        .map(|tone| (tone, percent))
}

/// A keyword utility's typed value, from `KEYWORDS`. `None` only for a scale key the scale does not have.
fn keyword_val(keyword: &Keyword) -> Option<Val> {
    Some(match *keyword {
        Keyword::Css(value) => Val::Css(value),
        Keyword::Px(px) => Val::Len(px),
        Keyword::Pct(percent) => Val::Pct(percent),
        Keyword::Num(value) => Val::Num(value),
        Keyword::Flag(on) => Val::Flag(on),
        Keyword::Origin(origin) => Val::Origin(origin),
        Keyword::Scale(scale, key) => entry_val(scale_entry(scale, key)?),
    })
}

/// The entry of a scale table (`SCALE_*`), named by the pattern's `values` key (`spacing`, `typeStyle`).
enum Entry {
    Value(Value),
    Layers(&'static [ShadowLayer]),
    Size(FontSize),
    Type(TypeStyle),
    Family(&'static [&'static str]),
}

fn scale_entry(scale: &str, key: &str) -> Option<Entry> {
    fn find<T: Copy>(table: &[(&str, T)], key: &str) -> Option<T> {
        table
            .iter()
            .find(|(name, _)| *name == key)
            .map(|(_, value)| *value)
    }
    Some(match scale {
        "spacing" => Entry::Value(find(SCALE_SPACING, key)?),
        "container" => Entry::Value(find(SCALE_CONTAINER, key)?),
        "controlSize" => Entry::Value(find(SCALE_CONTROL_SIZE, key)?),
        "headerSize" => Entry::Value(find(SCALE_HEADER_SIZE, key)?),
        "radius" => Entry::Value(find(SCALE_RADIUS, key)?),
        "borderWidth" => Entry::Value(find(SCALE_BORDER_WIDTH, key)?),
        "ringWidth" => Entry::Value(find(SCALE_RING_WIDTH, key)?),
        "outlineWidth" => Entry::Value(find(SCALE_OUTLINE_WIDTH, key)?),
        "outlineOffset" => Entry::Value(find(SCALE_OUTLINE_OFFSET, key)?),
        "typeStyle" => Entry::Type(find(SCALE_TYPE_STYLE, key)?),
        "fontFamily" => Entry::Family(find(SCALE_FONT_FAMILY, key)?),
        "fontWeight" => Entry::Value(find(SCALE_FONT_WEIGHT, key)?),
        "fontSize" => Entry::Size(find(SCALE_FONT_SIZE, key)?),
        "leading" => Entry::Value(find(SCALE_LEADING, key)?),
        "lineClamp" => Entry::Value(find(SCALE_LINE_CLAMP, key)?),
        "tracking" => Entry::Value(find(SCALE_TRACKING, key)?),
        "decoration" => Entry::Value(find(SCALE_DECORATION, key)?),
        "justify" => Entry::Value(find(SCALE_JUSTIFY, key)?),
        "alignItems" => Entry::Value(find(SCALE_ALIGN_ITEMS, key)?),
        "alignSelf" => Entry::Value(find(SCALE_ALIGN_SELF, key)?),
        "growShrink" => Entry::Value(find(SCALE_GROW_SHRINK, key)?),
        "order" => Entry::Value(find(SCALE_ORDER, key)?),
        "overflowAxis" => Entry::Value(find(SCALE_OVERFLOW_AXIS, key)?),
        "cursor" => Entry::Value(find(SCALE_CURSOR, key)?),
        "zIndex" => Entry::Value(find(SCALE_Z_INDEX, key)?),
        "opacity" => Entry::Value(find(SCALE_OPACITY, key)?),
        "duration" => Entry::Value(find(SCALE_DURATION, key)?),
        "ease" => Entry::Value(find(SCALE_EASE, key)?),
        "translate" => Entry::Value(find(SCALE_TRANSLATE, key)?),
        "rotate" => Entry::Value(find(SCALE_ROTATE, key)?),
        "scale" => Entry::Value(find(SCALE_SCALE, key)?),
        "blendMode" => Entry::Value(find(SCALE_BLEND_MODE, key)?),
        "shadow" => Entry::Layers(find(SCALE_SHADOW, key)?),
        "blur" => Entry::Value(find(SCALE_BLUR, key)?),
        "strokeWidth" => Entry::Value(find(SCALE_STROKE_WIDTH, key)?),
        _ => return None,
    })
}

fn entry_val(entry: Entry) -> Val {
    match entry {
        Entry::Value(value) => match value {
            Value::Px(px) => Val::Len(px),
            Value::Percent(percent) => Val::Pct(percent),
            Value::Em(em) => Val::Em(em),
            Value::Ms(ms) => Val::Ms(ms),
            Value::Num(num) => Val::Num(num),
            Value::Bezier(curve) => Val::Bezier(curve),
            Value::Css(css) => Val::Css(css),
        },
        Entry::Layers(layers) => Val::Shadow(layers),
        Entry::Size(size) => Val::Size(size),
        Entry::Type(style) => Val::Type(style),
        Entry::Family(names) => Val::Family(names),
    }
}

/// The negated length or number, for a pattern that allows a leading `-`.
fn negate(value: Val) -> Option<Val> {
    Some(match value {
        Val::Len(v) => Val::Len(-v),
        Val::Pct(v) => Val::Pct(-v),
        Val::Num(v) => Val::Num(-v),
        Val::Em(v) => Val::Em(-v),
        _ => return None,
    })
}

// ---------------------------------------------------------------------------------------------------------------------
// Colours
// ---------------------------------------------------------------------------------------------------------------------

/// The colour of a `bg-`, `text-`, `border-`, `ring-`, `outline-`, `fill-`, `stroke-` value (`name` is the text after the
/// slot), with an optional `/NN` alpha. The colour name is an arbitrary value, a keyword, an intent, a role or a palette.
fn colour_val(name: &str, slot: Option<usize>, ctx: &Ctx) -> Option<Pair> {
    let (base, percent) = split_alpha(name)?;
    let pair = colour_base(base, slot, ctx)?;
    Some(alpha(pair, percent))
}

/// The colour of a name without its alpha.
fn colour_base(base: &str, slot: Option<usize>, ctx: &Ctx) -> Option<Pair> {
    if let Some(inner) = base
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
    {
        if let Some(hex) = inner.strip_prefix('#') {
            return hex_pair(hex);
        }
        let var = inner.strip_prefix("var(")?.strip_suffix(')')?;
        return TONE
            .iter()
            .find(|tone| tone.replaces == Some(var))
            .map(|tone| palette_at(ctx, tone.shade));
    }
    if COLOUR_KEYWORDS.contains(&base) {
        return match base {
            "transparent" => Some(transparent_pair()),
            _ => role("ink"),
        };
    }
    if let Some(index) = slot
        && let Some((_, roles)) = COLOUR_INTENTS.iter().find(|(intent, _)| *intent == base)
    {
        return role(roles[index]);
    }
    if COLOUR_ROLES.iter().any(|(name, _)| *name == base) {
        return role(base);
    }
    palette_colour(base)
}

/// The index of the colour slot in an intent's four roles: text, background, border, ring.
fn slot_of(group: &str) -> Option<usize> {
    match group {
        "text-color" => Some(0),
        "bg-color" | "fill-color" => Some(1),
        "stroke-color" => Some(2),
        "ring-color" | "outline-color" | "ring-offset-color" => Some(3),
        group if group.starts_with("border-color") => Some(2),
        _ => None,
    }
}

/// A role by its web key (`surface-raised`, `ink`), through `COLOUR_ROLES` to the token path.
fn role(name: &str) -> Option<Pair> {
    let (_, path) = COLOUR_ROLES.iter().find(|(key, _)| *key == name)?;
    let (_, light, dark) = ROLES.iter().find(|(token, _, _)| *token == *path)?;
    Some((rgba(*light), rgba(*dark)))
}

/// A palette name (its bare shade, 500) or a palette and shade (`primary-600`).
fn palette_colour(name: &str) -> Option<Pair> {
    if COLOUR_PALETTES.iter().any(|(palette, _)| *palette == name) {
        return ramp_at(name, COLOUR_BARE_SHADE);
    }
    let (palette, shade) = name.rsplit_once('-')?;
    ramp_at(palette, shade.parse().ok()?)
}

/// The colour of a palette at a shade. `None` if the palette or the shade is not in the ramps.
fn ramp_at(palette: &str, shade: u16) -> Option<Pair> {
    let index = shade_index(shade)?;
    let (_, ramp) = RAMPS.iter().find(|(name, _)| *name == palette)?;
    let (light, dark) = ramp[index];
    Some((rgba(light), rgba(dark)))
}

/// The palette of the `color` variant at a shade, for the tone utilities. Transparent without a palette.
fn palette_at(ctx: &Ctx, shade: u16) -> Pair {
    ctx.palette
        .and_then(|name| ramp_at(name, shade))
        .unwrap_or_else(transparent_pair)
}

/// The index of a web shade in a ramp: 50 to 950, with 500 the default.
fn shade_index(shade: u16) -> Option<usize> {
    match shade {
        50 => Some(0),
        100 => Some(1),
        200 => Some(2),
        300 => Some(3),
        400 => Some(4),
        500 => Some(5),
        600 => Some(6),
        700 => Some(7),
        800 => Some(8),
        900 => Some(9),
        950 => Some(10),
        _ => None,
    }
}

/// A hex colour without its `#`: three, six or eight digits.
fn hex_pair(hex: &str) -> Option<Pair> {
    let digits: Vec<u8> = hex
        .chars()
        .map(|ch| ch.to_digit(16).map(|digit| digit as u8))
        .collect::<Option<_>>()?;
    let (red, green, blue, alpha) = match digits.as_slice() {
        [r, g, b] => (r * 17, g * 17, b * 17, 255),
        [r1, r2, g1, g2, b1, b2] => (r1 * 16 + r2, g1 * 16 + g2, b1 * 16 + b2, 255),
        [r1, r2, g1, g2, b1, b2, a1, a2] => {
            (r1 * 16 + r2, g1 * 16 + g2, b1 * 16 + b2, a1 * 16 + a2)
        }
        _ => return None,
    };
    let colour = Color::from_argb_u8(alpha, red, green, blue);
    Some((colour, colour))
}

/// Splits `primary/10` into `("primary", 10)`. A name with no alpha is 100 percent.
fn split_alpha(name: &str) -> Option<(&str, u32)> {
    match name.rsplit_once('/') {
        Some((base, alpha)) => Some((base, percent(alpha)?)),
        None => Some((name, 100)),
    }
}

fn percent(value: &str) -> Option<u32> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    value.parse::<u32>().ok().filter(|p| *p <= 100)
}

/// The pair with its alpha scaled by a percentage.
fn alpha(pair: Pair, percent: u32) -> Pair {
    (scale_alpha(pair.0, percent), scale_alpha(pair.1, percent))
}

/// The palette the `color` variant names. `auto` is the theme's own default palette (the spec's `color` default), and
/// `None` when no palette is chosen or the name is not a palette.
fn palette_choice(chosen: &[(&str, &str)], defaults: &[(&str, &str)]) -> Option<&'static str> {
    let requested = selected("color", chosen, defaults)?;
    let name = if requested == "auto" {
        selected("color", &[], defaults).unwrap_or("primary")
    } else {
        requested
    };
    COLOUR_PALETTES
        .iter()
        .find(|(palette, _)| *palette == name)
        .map(|(palette, _)| *palette)
}

// ---------------------------------------------------------------------------------------------------------------------
// Web-only classes: the regular expressions of the table
// ---------------------------------------------------------------------------------------------------------------------

/// Whether a web-only pattern of the table claims a utility. Used only to tell a web-only class from an unknown one.
fn is_web_utility(utility: &str) -> bool {
    PATTERNS
        .iter()
        .filter(|pattern| !pattern.shared)
        .any(|pattern| {
            if !pattern.matches.is_empty() {
                regex_matches(pattern.matches, utility)
            } else if !pattern.keyword.is_empty() {
                pattern.keyword == utility
            } else {
                utility
                    .strip_prefix(pattern.prefix)
                    .and_then(|rest| rest.strip_prefix('-'))
                    .is_some_and(|rest| !rest.is_empty())
            }
        })
}

/// A regular expression of the subset the spec's `matches` patterns use: literals, `.`, classes (`[...]`, `\d`, `\w`),
/// groups with `|`, the `?`, `*`, `+` and `{m,n}` repeats, and the `^` and `$` anchors.
enum Re {
    Char(char),
    Any,
    Class(Vec<(char, char)>, bool),
    Alt(Vec<Vec<Re>>),
    Repeat(Box<Re>, usize, Option<usize>),
    Start,
    End,
}

/// Whether the whole of `text` matches the pattern.
fn regex_matches(pattern: &str, text: &str) -> bool {
    let chars: Vec<char> = pattern.chars().collect();
    let mut pos = 0;
    let ast = re_alt(&chars, &mut pos);
    let subject: Vec<char> = text.chars().collect();
    re_ends(&ast, &subject, &[0]).contains(&subject.len())
}

fn re_alt(chars: &[char], pos: &mut usize) -> Re {
    let mut branches = Vec::new();
    let mut seq = Vec::new();
    while let Some(&ch) = chars.get(*pos) {
        match ch {
            ')' => break,
            '|' => {
                *pos += 1;
                branches.push(std::mem::take(&mut seq));
            }
            _ => {
                let atom = re_atom(chars, pos);
                seq.push(re_repeat(chars, pos, atom));
            }
        }
    }
    branches.push(seq);
    Re::Alt(branches)
}

fn re_atom(chars: &[char], pos: &mut usize) -> Re {
    let ch = chars[*pos];
    *pos += 1;
    match ch {
        '^' => Re::Start,
        '$' => Re::End,
        '.' => Re::Any,
        '(' => {
            let inner = re_alt(chars, pos);
            *pos += 1;
            inner
        }
        '[' => re_class(chars, pos),
        '\\' => {
            let escaped = chars.get(*pos).copied().unwrap_or('\\');
            *pos += 1;
            escape_node(escaped)
        }
        other => Re::Char(other),
    }
}

fn escape_node(escaped: char) -> Re {
    match escaped {
        'd' => Re::Class(vec![('0', '9')], false),
        'w' => Re::Class(word_ranges(), false),
        other => Re::Char(other),
    }
}

fn word_ranges() -> Vec<(char, char)> {
    vec![('a', 'z'), ('A', 'Z'), ('0', '9'), ('_', '_')]
}

fn re_class(chars: &[char], pos: &mut usize) -> Re {
    let negated = chars.get(*pos) == Some(&'^');
    if negated {
        *pos += 1;
    }
    let mut ranges = Vec::new();
    while let Some(&ch) = chars.get(*pos) {
        *pos += 1;
        if ch == ']' {
            break;
        }
        if ch == '\\' {
            let escaped = chars.get(*pos).copied().unwrap_or('\\');
            *pos += 1;
            match escape_node(escaped) {
                Re::Class(more, _) => ranges.extend(more),
                Re::Char(literal) => ranges.push((literal, literal)),
                _ => {}
            }
            continue;
        }
        let range_follows =
            chars.get(*pos) == Some(&'-') && chars.get(*pos + 1).is_some_and(|next| *next != ']');
        if range_follows {
            ranges.push((ch, chars[*pos + 1]));
            *pos += 2;
        } else {
            ranges.push((ch, ch));
        }
    }
    Re::Class(ranges, negated)
}

fn re_repeat(chars: &[char], pos: &mut usize, atom: Re) -> Re {
    let (min, max) = match chars.get(*pos) {
        Some('?') => (0, Some(1)),
        Some('*') => (0, None),
        Some('+') => (1, None),
        Some('{') => {
            let Some(offset) = chars[*pos..].iter().position(|ch| *ch == '}') else {
                return atom;
            };
            let body: String = chars[*pos + 1..*pos + offset].iter().collect();
            *pos += offset + 1;
            let count = |text: &str| text.parse::<usize>().ok();
            let bounds = match body.split_once(',') {
                Some((low, "")) => (count(low).unwrap_or(0), None),
                Some((low, high)) => (count(low).unwrap_or(0), count(high)),
                None => {
                    let exact = count(&body).unwrap_or(0);
                    (exact, Some(exact))
                }
            };
            return Re::Repeat(Box::new(atom), bounds.0, bounds.1);
        }
        _ => return atom,
    };
    *pos += 1;
    Re::Repeat(Box::new(atom), min, max)
}

fn class_has(ranges: &[(char, char)], ch: char) -> bool {
    ranges
        .iter()
        .any(|(low, high)| (*low..=*high).contains(&ch))
}

/// The end positions of a node matched from each of the start positions.
fn re_ends(node: &Re, text: &[char], starts: &[usize]) -> Vec<usize> {
    let mut ends: Vec<usize> = match node {
        Re::Start => starts.iter().copied().filter(|s| *s == 0).collect(),
        Re::End => starts
            .iter()
            .copied()
            .filter(|s| *s == text.len())
            .collect(),
        Re::Char(expected) => starts
            .iter()
            .copied()
            .filter(|s| text.get(*s) == Some(expected))
            .map(|s| s + 1)
            .collect(),
        Re::Any => starts
            .iter()
            .copied()
            .filter(|s| *s < text.len())
            .map(|s| s + 1)
            .collect(),
        Re::Class(ranges, negated) => starts
            .iter()
            .copied()
            .filter(|s| {
                text.get(*s)
                    .is_some_and(|ch| class_has(ranges, *ch) != *negated)
            })
            .map(|s| s + 1)
            .collect(),
        Re::Alt(branches) => branches
            .iter()
            .flat_map(|branch| {
                branch.iter().fold(starts.to_vec(), |current, node| {
                    re_ends(node, text, &current)
                })
            })
            .collect(),
        Re::Repeat(inner, min, max) => {
            let mut result = Vec::new();
            let mut current = starts.to_vec();
            if *min == 0 {
                result.extend(current.iter().copied());
            }
            for count in 1..=max.unwrap_or(text.len() + 1) {
                current = re_ends(inner, text, &current);
                current.sort_unstable();
                current.dedup();
                if current.is_empty() {
                    break;
                }
                if count >= *min {
                    result.extend(current.iter().copied());
                }
            }
            result
        }
    };
    ends.sort_unstable();
    ends.dedup();
    ends
}

// ---------------------------------------------------------------------------------------------------------------------
// Merge: the rules of a slot, in cascade order
// ---------------------------------------------------------------------------------------------------------------------

/// Adds a rule to the cascade. It replaces an earlier rule of the same conditions and group, and removes the earlier
/// rules of the groups it overrides (`padding` removes `padding-x`, `padding-top`, ...).
fn merge_push(rules: &mut Vec<Rule>, rule: Rule) {
    let overridden: &[&str] = match GROUP_OVERRIDES
        .iter()
        .find(|(group, _)| *group == rule.group)
    {
        Some((_, list)) => list,
        None => &[],
    };
    rules.retain(|earlier| {
        earlier.cond != rule.cond
            || (earlier.group != rule.group && !overridden.contains(&earlier.group))
    });
    rules.push(rule);
}

/// The cascade rank of a condition: how many conditions it has. Rules with more conditions apply after plain ones.
fn rank(cond: &Cond) -> u32 {
    cond.part.count_ones()
        + cond.root.count_ones()
        + u32::from(cond.dark)
        + u32::from(cond.reduced)
        + u32::from(cond.min_width > 0.0)
}

fn push_token(rules: &mut Vec<Rule>, token: &str, ctx: &Ctx) {
    match parse_class(token, ctx) {
        Ok(rule) => merge_push(rules, rule),
        Err(problem) => note_skipped(token, problem.is_web()),
    }
}

fn push_classes(rules: &mut Vec<Rule>, classes: &str, ctx: &Ctx) {
    for token in classes.split_whitespace() {
        push_token(rules, token, ctx);
    }
}

/// The value of a variant key: the caller's choice, else the theme default.
fn selected<'a>(
    key: &str,
    chosen: &[(&'a str, &'a str)],
    defaults: &[(&'a str, &'a str)],
) -> Option<&'a str> {
    chosen
        .iter()
        .chain(defaults)
        .find(|(name, _)| same_name(name, key))
        .map(|(_, value)| *value)
}

/// Whether two spec names are the same name in different spellings: the web's `leadingIcon` and Slint's
/// `leading-icon` (plan 4.1 naming rules). Case and `-` are ignored.
fn same_name(a: &str, b: &str) -> bool {
    let mut left = a.bytes().filter(|byte| *byte != b'-');
    let mut right = b.bytes().filter(|byte| *byte != b'-');
    loop {
        match (left.next(), right.next()) {
            (None, None) => return true,
            (Some(x), Some(y)) if x.eq_ignore_ascii_case(&y) => {}
            _ => return false,
        }
    }
}

/// One slot's theme classes in cascade order: base, the chosen variants, the matching compounds.
fn push_theme_slot(
    rules: &mut Vec<Rule>,
    theme: &Theme,
    slot: &str,
    chosen: &[(&str, &str)],
    defaults: &[(&str, &str)],
    ctx: &Ctx,
) {
    for (entry_slot, classes) in theme.base {
        if same_name(entry_slot, slot) {
            push_classes(rules, classes, ctx);
        }
    }
    for (key, values) in theme.variants {
        let Some(value) = selected(key, chosen, defaults) else {
            continue;
        };
        for (candidate, slot_classes) in values.iter() {
            if *candidate == value {
                for (entry_slot, classes) in slot_classes.iter() {
                    if same_name(entry_slot, slot) {
                        push_classes(rules, classes, ctx);
                    }
                }
            }
        }
    }
    for compound in theme.compound {
        let matched = compound.when.iter().all(|(key, allowed)| {
            // A compound lists its values comma-separated in one entry (`"rounded,pill"`).
            selected(key, chosen, defaults).is_some_and(|value| {
                allowed
                    .iter()
                    .any(|list| list.split(',').any(|item| item == value))
            })
        });
        if matched {
            for (entry_slot, classes) in compound.class {
                if same_name(entry_slot, slot) {
                    push_classes(rules, classes, ctx);
                }
            }
        }
    }
}

/// Builds the cascade for one slot: the default text colour, the theme's base, variants and compounds (and its root's
/// for text), then the caller's `extra`. Rules apply in the order of their conditions, so the important ones come last.
fn parse_rules(
    component: &str,
    slot: &str,
    variants: &str,
    extra: &str,
    inherit_root: bool,
) -> Vec<Rule> {
    let chosen: Vec<(&str, &str)> = variants
        .split_whitespace()
        .filter_map(|pair| pair.split_once('='))
        .collect();
    let theme = THEMES.iter().find(|theme| theme.name == component);
    let defaults: &[(&str, &str)] = match theme {
        Some(theme) => theme.defaults,
        None => &[],
    };
    let ctx = Ctx {
        palette: palette_choice(&chosen, defaults),
    };
    let mut rules = Vec::new();
    // The default text colour is the ink role, so any class overrides it.
    let ink = role("ink").unwrap_or_else(transparent_pair);
    merge_push(
        &mut rules,
        Rule {
            cond: Cond::default(),
            group: "text-color",
            val: Val::Colour(ink),
        },
    );
    let root = theme
        .and_then(|theme| theme.slots.first().copied())
        .unwrap_or("root");
    if inherit_root && !same_name(root, slot) {
        push_slot_cascade(&mut rules, theme, component, root, &chosen, defaults, &ctx);
    }
    push_slot_cascade(&mut rules, theme, component, slot, &chosen, defaults, &ctx);
    push_classes(&mut rules, extra, &ctx);
    rules.sort_by_key(|rule| (rule.cond.important, rank(&rule.cond)));
    rules
}

/// One slot's cascade below the caller's classes: the theme's base, variants and compounds, then the app config's classes
/// for the slot (README 4.3: theme base < variant < compound < app config < ui < class).
fn push_slot_cascade(
    rules: &mut Vec<Rule>,
    theme: Option<&Theme>,
    component: &str,
    slot: &str,
    chosen: &[(&str, &str)],
    defaults: &[(&str, &str)],
    ctx: &Ctx,
) {
    if let Some(theme) = theme {
        push_theme_slot(rules, theme, slot, chosen, defaults, ctx);
    }
    push_app_slot(rules, component, slot, ctx);
}

/// The app config's classes for one slot: `ui.<component>.<slot>`, matched by spec name (`leadingIcon`, `leading-icon`).
fn push_app_slot(rules: &mut Vec<Rule>, component: &str, slot: &str, ctx: &Ctx) {
    APP_CONFIG.with_borrow(|config| {
        for (name, slots) in &config.ui {
            if !same_name(name, component) {
                continue;
            }
            for (entry_slot, classes) in slots {
                if same_name(entry_slot, slot) {
                    push_classes(rules, classes, ctx);
                }
            }
        }
    });
}

// ---------------------------------------------------------------------------------------------------------------------
// Fold: the rules applied to one state
// ---------------------------------------------------------------------------------------------------------------------

/// The values of a fold: the box and text being built, and the values that depend on the final font size or on more
/// than one class (the sides, the radii, the shadow, the font size and the leading).
struct Acc {
    dark: bool,
    zoom: f32,
    text_scale: f32,
    b: BoxStyle,
    t: TextStyle,
    /// The font size before the zoom and text scale (the `text-*` size).
    font_px: f32,
    leading: Option<Leading>,
    /// A `leading-*` class. It wins over the line height of any `text-*` size whatever the class order, as in CSS
    /// (`leading-*` sets `--tw-leading`, which the size's line height reads).
    leading_set: Option<Leading>,
    tracking: Option<f32>,
    inset: bool,
    shadow: Option<ShadowLayer>,
    shadow_colour: Option<Pair>,
    /// Top, right, bottom, left.
    pad: [f32; 4],
    /// Top, right, bottom, left.
    margin: [f32; 4],
    /// Top, right, bottom, left.
    border: [f32; 4],
    /// Top left, top right, bottom right, bottom left.
    radius: [f32; 4],
}

/// A line height: an absolute length in px, or a multiple of the font size.
#[derive(Clone, Copy)]
enum Leading {
    Px(f32),
    Multiple(f32),
}

impl Acc {
    fn new(env: &Env) -> Self {
        Self {
            dark: env.dark,
            zoom: env.zoom,
            text_scale: env.text_scale,
            b: box_default(),
            t: text_default(),
            font_px: TEXT_SM,
            leading: None,
            leading_set: None,
            tracking: None,
            inset: false,
            shadow: None,
            shadow_colour: None,
            pad: [0.0; 4],
            margin: [0.0; 4],
            border: [0.0; 4],
            radius: [0.0; 4],
        }
    }

    fn set_visible(&mut self, on: bool) {
        self.b.visible = on;
        self.t.visible = on;
    }

    fn apply(&mut self, group: &str, val: Val) {
        let z = self.zoom;
        if let Some(mask) = group_mask(group, "padding", SIDE_SUFFIXES) {
            if let Val::Len(px) = val {
                set_mask(&mut self.pad, mask, SIDE_BITS, px * z);
            }
            return;
        }
        if let Some(mask) = group_mask(group, "margin", SIDE_SUFFIXES) {
            if let Val::Len(px) = val {
                set_mask(&mut self.margin, mask, SIDE_BITS, px * z);
            }
            return;
        }
        if let Some(mask) = group_mask(group, "border-width", SIDE_SUFFIXES) {
            if let Val::Len(px) = val {
                set_mask(&mut self.border, mask, SIDE_BITS, px * z);
            }
            return;
        }
        if let Some(mask) = group_mask(group, "rounded", CORNER_SUFFIXES) {
            if let Val::Len(px) = val {
                set_mask(&mut self.radius, mask, CORNER_BITS, px * z);
            }
            return;
        }
        match (group, val) {
            ("border-style", Val::Css("none")) => self.border = [0.0; 4],
            ("bg-color", Val::Colour(pair)) => self.b.background = pick(pair, self.dark),
            ("text-color", Val::Colour(pair)) => self.t.color = pick(pair, self.dark),
            ("ring-color" | "outline-color", Val::Colour(pair)) => {
                self.b.outline_color = pick(pair, self.dark)
            }
            ("ring-offset-color", Val::Colour(pair)) => {
                self.b.ring_offset_color = pick(pair, self.dark)
            }
            ("shadow-color", Val::Colour(pair)) => self.shadow_colour = Some(pair),
            ("fill-color", Val::Colour(pair)) => self.b.fill = pick(pair, self.dark),
            ("stroke-color", Val::Colour(pair)) => self.b.stroke = pick(pair, self.dark),
            (group, Val::Colour(pair)) if group.starts_with("border-color") => {
                self.b.border_color = pick(pair, self.dark);
            }
            ("gap" | "gap-x" | "gap-y" | "space-x" | "space-y", Val::Len(px)) => {
                self.b.spacing = px * z
            }
            ("width", value) => {
                let (px, fill, fraction) = dimension(value, z);
                self.b.width = px;
                self.b.fill_width = fill;
                self.b.width_fraction = fraction;
            }
            ("height", value) => {
                let (px, fill, fraction) = dimension(value, z);
                self.b.height = px;
                self.b.fill_height = fill;
                self.b.height_fraction = fraction;
            }
            ("size", value) => {
                let (px, fill, fraction) = dimension(value, z);
                self.b.width = px;
                self.b.height = px;
                self.b.fill_width = fill;
                self.b.fill_height = fill;
                self.b.width_fraction = fraction;
                self.b.height_fraction = fraction;
            }
            ("min-width", value) => self.b.min_width = length_or_zero(value, z),
            ("min-height", value) => self.b.min_height = length_or_zero(value, z),
            ("max-width", value) => self.b.max_width = length_or_zero(value, z),
            ("max-height", value) => self.b.max_height = length_or_zero(value, z),
            ("aspect-ratio", Val::Num(ratio)) => self.b.aspect_ratio = ratio,
            ("ring-width" | "outline-width", Val::Len(px)) => self.b.outline_width = px * z,
            ("outline-style", Val::Css("none")) => self.b.outline_width = 0.0,
            ("outline-offset" | "ring-offset-width", Val::Len(px)) => {
                self.b.outline_offset = px * z
            }
            ("ring-inset", Val::Flag(on)) => self.inset = on,
            ("shadow", Val::Shadow(layers)) => self.shadow = representative_layer(layers),
            ("shadow", Val::Css("none")) => self.shadow = None,
            ("opacity", Val::Num(value)) => self.b.opacity = value,
            ("backdrop-blur", Val::Len(px)) => self.b.backdrop_blur = px * z,
            ("stroke-width", Val::Len(px)) => self.b.stroke_width = px * z,
            ("display", Val::Css("none")) => self.set_visible(false),
            ("visibility", Val::Css("hidden")) => self.set_visible(false),
            ("visibility", Val::Css("visible")) => self.set_visible(true),
            ("sr-only", Val::Flag(true)) => self.set_visible(false),
            ("justify-content", Val::Css(css)) => {
                if let Some(align) = align_of(css) {
                    self.b.alignment = align;
                }
            }
            ("align-items", Val::Css(css)) => {
                if let Some(align) = align_of(css) {
                    self.b.cross_alignment = align;
                }
            }
            ("align-self", Val::Css(css)) => self.b.align_self = align_of(css),
            ("flex-direction", Val::Css(css)) => self.b.column = css.starts_with("column"),
            ("flex", Val::Num(grow)) => {
                self.b.flex_grow = grow;
                self.b.flex_shrink = if grow > 0.0 { 1.0 } else { 0.0 };
                self.b.flex_basis = 0.0;
            }
            ("grow", Val::Num(grow)) => self.b.flex_grow = grow,
            ("shrink", Val::Num(shrink)) => self.b.flex_shrink = shrink,
            ("flex-basis", Val::Len(px)) => self.b.flex_basis = px * z,
            ("flex-basis", Val::Pct(percent)) => {
                self.b.flex_basis = 0.0;
                self.b.flex_basis_fraction = percent / 100.0;
            }
            ("overflow", Val::Css(css)) => {
                self.b.clip_x = clips(css);
                self.b.clip_y = clips(css);
            }
            ("overflow-x", Val::Css(css)) => self.b.clip_x = clips(css),
            ("overflow-y", Val::Css(css)) => self.b.clip_y = clips(css),
            ("text-overflow", Val::Css(css)) => {
                if css == "ellipsis" {
                    self.t.wrap = Wrap::NoWrap;
                    self.t.overflow = Overflow::Elide;
                } else {
                    self.t.overflow = Overflow::Clip;
                }
            }
            ("white-space", Val::Css(css)) => {
                self.t.wrap = if css == "nowrap" {
                    Wrap::NoWrap
                } else {
                    Wrap::WordWrap
                };
            }
            ("text-wrap", Val::Css(css)) => {
                self.t.wrap = if css == "nowrap" {
                    Wrap::NoWrap
                } else {
                    Wrap::WordWrap
                };
            }
            ("text-transform", Val::Css(css)) => {
                self.t.uppercase = css == "uppercase";
                self.t.lowercase = css == "lowercase";
                self.t.capitalize = css == "capitalize";
            }
            ("text-align", Val::Css(css)) => {
                self.t.horizontal_alignment = match css {
                    "center" => TextAlign::Center,
                    "right" | "end" => TextAlign::Right,
                    _ => TextAlign::Left,
                };
            }
            ("text-decoration", Val::Css(css)) => {
                self.t.underline = css == "underline";
                self.t.line_through = css == "line-through";
            }
            ("font-style", Val::Css(css)) => self.t.italic = css == "italic",
            ("line-clamp", Val::Num(lines)) => self.t.line_clamp = lines as u32,
            ("text-style", Val::Type(style)) => {
                self.font_px = style.size;
                self.leading = Some(Leading::Px(style.leading));
                self.t.font_weight = i32::from(style.weight);
                self.t.font_family = family_name(style.family);
            }
            ("text-size", Val::Size(size)) => {
                self.font_px = size.size;
                self.leading = Some(Leading::Px(size.leading));
            }
            ("text-style" | "text-size", Val::Len(px)) => self.font_px = px,
            ("font-family", Val::Family(names)) => {
                if let Some(first) = names.first().copied() {
                    self.t.font_family = first;
                }
            }
            ("font-weight", Val::Num(weight)) => self.t.font_weight = weight as i32,
            ("leading", Val::Len(px)) => self.leading_set = Some(Leading::Px(px)),
            ("leading", Val::Num(multiple)) => self.leading_set = Some(Leading::Multiple(multiple)),
            ("tracking", Val::Em(em)) => self.tracking = Some(em),
            ("z-index", Val::Num(index)) => self.b.z_index = index as i32,
            ("pointer-events", Val::Css(css)) => self.b.pointer_events = css != "none",
            ("cursor", Val::Css(css)) => self.b.cursor = css,
            ("transition-property", Val::Css(css)) => self.b.transition_property = css,
            ("transition-duration", Val::Ms(ms)) => self.b.transition_ms = ms,
            ("transition-timing", Val::Bezier(curve)) => self.b.transition_ease = curve,
            ("translate-x", Val::Len(px)) => self.b.translate[0] = px * z,
            ("translate-x", Val::Pct(percent)) => self.b.translate_fraction[0] = percent / 100.0,
            ("translate-y", Val::Len(px)) => self.b.translate[1] = px * z,
            ("translate-y", Val::Pct(percent)) => self.b.translate_fraction[1] = percent / 100.0,
            ("rotate", Val::Num(degrees)) => self.b.rotate = degrees,
            ("scale", Val::Num(factor)) => self.b.scale = factor,
            ("transform-origin", Val::Origin(origin)) => self.b.transform_origin = origin,
            _ => {}
        }
    }

    /// The box and the text, with the values that depend on the final font size and the outline inset resolved.
    fn finish(self) -> (BoxStyle, TextStyle) {
        let z = self.zoom;
        let mut b = self.b;
        let mut t = self.t;
        [
            b.padding_top,
            b.padding_right,
            b.padding_bottom,
            b.padding_left,
        ] = self.pad;
        b.margin = self.margin;
        b.border_sides = self.border;
        b.border_width = self.border.iter().copied().fold(0.0, f32::max);
        [
            b.radius_top_left,
            b.radius_top_right,
            b.radius_bottom_right,
            b.radius_bottom_left,
        ] = self.radius;
        if self.inset {
            b.outline_offset = -b.outline_width;
        }
        if b.aspect_ratio > 0.0 {
            if b.width > 0.0 && b.height <= 0.0 {
                b.height = b.width / b.aspect_ratio;
            } else if b.height > 0.0 && b.width <= 0.0 {
                b.width = b.height * b.aspect_ratio;
            }
        }
        match self.shadow {
            Some(layer) => {
                let colour = self
                    .shadow_colour
                    .unwrap_or((rgba(layer.light), rgba(layer.dark)));
                b.shadow_color = pick(colour, self.dark);
                b.shadow_blur = layer.blur * z;
                b.shadow_offset_y = layer.y * z;
                b.shadow_spread = layer.spread * z;
            }
            None => b.shadow_color = transparent(),
        }
        t.font_size = self.font_px * z * self.text_scale;
        t.line_height = match self.leading_set.or(self.leading) {
            Some(Leading::Px(px)) => px * z * self.text_scale,
            Some(Leading::Multiple(multiple)) => multiple * t.font_size,
            None => 0.0,
        };
        t.letter_spacing = self.tracking.map_or(0.0, |em| em * t.font_size);
        (b, t)
    }
}

/// The group's suffix, checked against a table of suffixes: the mask of the sides or corners it names.
fn group_mask(group: &str, base: &str, suffixes: &[(&str, u8)]) -> Option<u8> {
    let rest = group.strip_prefix(base)?;
    suffixes
        .iter()
        .find(|(suffix, _)| *suffix == rest)
        .map(|(_, mask)| *mask)
}

/// Sets the values of the sides (or corners) in `mask`. `bits` is the bit of each entry, in entry order.
fn set_mask(values: &mut [f32; 4], mask: u8, bits: [u8; 4], value: f32) {
    for (slot, bit) in values.iter_mut().zip(bits) {
        if mask & bit != 0 {
            *slot = value;
        }
    }
}

/// A width, height or size: its length, whether it fills the parent, and its fraction of the parent.
fn dimension(value: Val, z: f32) -> (f32, bool, f32) {
    match value {
        Val::Len(px) => (px * z, false, 0.0),
        Val::Pct(percent) if percent >= 100.0 => (0.0, true, 0.0),
        Val::Pct(percent) => (0.0, false, percent / 100.0),
        _ => (0.0, false, 0.0),
    }
}

fn length_or_zero(value: Val, z: f32) -> f32 {
    match value {
        Val::Len(px) => px * z,
        _ => 0.0,
    }
}

/// The layer of a shadow with the largest blur: the dominant one of the Tailwind shadow.
fn representative_layer(layers: &[ShadowLayer]) -> Option<ShadowLayer> {
    layers
        .iter()
        .copied()
        .max_by(|a, b| a.blur.total_cmp(&b.blur))
}

/// Whether an overflow value clips its content.
fn clips(css: &str) -> bool {
    matches!(css, "hidden" | "clip")
}

/// A CSS alignment keyword as a layout alignment.
fn align_of(css: &str) -> Option<Align> {
    match css {
        "flex-start" | "start" => Some(Align::Start),
        "center" => Some(Align::Center),
        "flex-end" | "end" => Some(Align::End),
        "stretch" => Some(Align::Stretch),
        "space-between" => Some(Align::SpaceBetween),
        "space-around" => Some(Align::SpaceAround),
        "space-evenly" => Some(Align::SpaceEvenly),
        _ => None,
    }
}

/// The family name of a font family key (`sans`, `mono`): its first name in the table.
fn family_name(key: &str) -> &'static str {
    SCALE_FONT_FAMILY
        .iter()
        .find(|(name, _)| *name == key)
        .and_then(|(_, names)| names.first().copied())
        .unwrap_or("Noto Sans")
}

fn fold(rules: &[Rule], state: &State, root: &State, env: &Env) -> Acc {
    let mut acc = Acc::new(env);
    for rule in rules {
        if rule.applies(state.bits, root.bits, env) {
            acc.apply(rule.group, rule.val);
        }
    }
    acc
}

fn box_default() -> BoxStyle {
    BoxStyle {
        background: transparent(),
        border_color: transparent(),
        border_width: 0.0,
        border_sides: [0.0; 4],
        radius_top_left: 0.0,
        radius_top_right: 0.0,
        radius_bottom_left: 0.0,
        radius_bottom_right: 0.0,
        padding_left: 0.0,
        padding_top: 0.0,
        padding_right: 0.0,
        padding_bottom: 0.0,
        margin: [0.0; 4],
        spacing: 0.0,
        fill_width: false,
        fill_height: false,
        width: 0.0,
        height: 0.0,
        width_fraction: 0.0,
        height_fraction: 0.0,
        min_width: 0.0,
        min_height: 0.0,
        max_width: 0.0,
        max_height: 0.0,
        aspect_ratio: 0.0,
        outline_color: transparent(),
        outline_width: 0.0,
        outline_offset: 0.0,
        ring_offset_color: transparent(),
        shadow_color: transparent(),
        shadow_blur: 0.0,
        shadow_offset_y: 0.0,
        shadow_spread: 0.0,
        opacity: 1.0,
        visible: true,
        alignment: Align::Start,
        cross_alignment: Align::Stretch,
        align_self: None,
        column: false,
        flex_grow: 0.0,
        flex_shrink: 1.0,
        flex_basis: 0.0,
        flex_basis_fraction: 0.0,
        clip_x: false,
        clip_y: false,
        z_index: 0,
        pointer_events: true,
        cursor: "auto",
        translate: [0.0; 2],
        translate_fraction: [0.0; 2],
        scale: 1.0,
        rotate: 0.0,
        transform_origin: [0.5, 0.5],
        transition_property: "",
        transition_ms: 0.0,
        transition_ease: [0.0, 0.0, 1.0, 1.0],
        backdrop_blur: 0.0,
        fill: transparent(),
        stroke: transparent(),
        stroke_width: 0.0,
    }
}

fn text_default() -> TextStyle {
    TextStyle {
        color: transparent(),
        font_size: 0.0,
        font_weight: 400,
        letter_spacing: 0.0,
        line_height: 0.0,
        wrap: Wrap::WordWrap,
        overflow: Overflow::Clip,
        uppercase: false,
        lowercase: false,
        capitalize: false,
        horizontal_alignment: TextAlign::Left,
        visible: true,
        font_family: "Noto Sans",
        italic: false,
        underline: false,
        line_through: false,
        line_clamp: 0,
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Cache
// ---------------------------------------------------------------------------------------------------------------------

thread_local! {
    static KEY: RefCell<String> = const { RefCell::new(String::new()) };
    static CACHE: RefCell<HashMap<String, Rc<[Rule]>>> = RefCell::new(HashMap::new());
    static APP_CONFIG: RefCell<AppConfig> = RefCell::new(AppConfig::default());
}

/// The parsed rules for one slot, from the cache. A hit builds no key: the key is written into a reused buffer.
fn rules_for(component: &str, slot: &str, variants: &str, extra: &str, text: bool) -> Rc<[Rule]> {
    KEY.with_borrow_mut(|key| {
        key.clear();
        key.push(if text { 't' } else { 'b' });
        for part in [component, slot, variants, extra] {
            key.push_str(part);
            key.push('\u{1f}');
        }
        CACHE.with_borrow_mut(|cache| {
            if let Some(rules) = cache.get(key.as_str()) {
                return Rc::clone(rules);
            }
            let rules: Rc<[Rule]> = parse_rules(component, slot, variants, extra, text).into();
            cache.insert(key.clone(), Rc::clone(&rules));
            rules
        })
    })
}

// ---------------------------------------------------------------------------------------------------------------------
// Colour helpers
// ---------------------------------------------------------------------------------------------------------------------

/// A generated colour as a Slint colour.
fn rgba(color: Rgba) -> Color {
    Color::from_argb_u8(color.a, color.r, color.g, color.b)
}

fn transparent() -> Color {
    Color::from_argb_u8(0, 0, 0, 0)
}

/// `alpha` times `percent` of 100, rounded.
fn alpha_byte(alpha: u8, percent: u32) -> u8 {
    ((u32::from(alpha) * percent + 50) / 100) as u8
}

fn scale_alpha(color: Color, percent: u32) -> Color {
    Color::from_argb_u8(
        alpha_byte(color.alpha(), percent),
        color.red(),
        color.green(),
        color.blue(),
    )
}

fn pick(pair: Pair, dark: bool) -> Color {
    if dark { pair.1 } else { pair.0 }
}

// ---------------------------------------------------------------------------------------------------------------------
// Debug logging of skipped classes
// ---------------------------------------------------------------------------------------------------------------------

/// In debug builds, logs a class the resolver skipped because it is outside the shared subset, once per process.
/// Web-only classes (animations, `select-none`, `left-1/2`) are part of the shared specs on purpose: the web applies
/// them and native has no use for them, so they are dropped without a log line.
#[cfg(debug_assertions)]
fn note_skipped(token: &str, web: bool) {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};

    if web {
        return;
    }
    static SEEN: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let seen = SEEN.get_or_init(|| Mutex::new(HashSet::new()));
    let Ok(mut set) = seen.lock() else {
        return;
    };
    if set.insert(token.to_owned()) {
        eprintln!("rimelight ui: skipped `{token}` (outside the shared subset)");
    }
}

#[cfg(not(debug_assertions))]
fn note_skipped(_token: &str, _web: bool) {}

/// In debug builds, logs an app config entry that [`configure`] ignores.
#[cfg(debug_assertions)]
fn note_ignored(what: &str) {
    eprintln!("rimelight ui: {what}; ignored");
}

#[cfg(not(debug_assertions))]
fn note_ignored(_what: &str) {}

/// The built-in UI string under a dotted key of `rimelight_design::ui_data::UI_STRINGS`: Portuguese when `portuguese`, otherwise
/// English. An unknown key is empty.
pub fn ui_string(key: &str, portuguese: bool) -> &'static str {
    rimelight_design::ui_data::UI_STRINGS
        .iter()
        .find(|(k, _, _)| *k == key)
        .map_or("", |(_, en, pt)| if portuguese { *pt } else { *en })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idle() -> State {
        State::default()
    }

    fn light() -> Env {
        Env::default()
    }

    /// The state with the named states on, by their `STATES` names.
    fn with(names: &[&str]) -> State {
        let flags: Vec<bool> = STATES
            .iter()
            .map(|state| names.contains(&state.name))
            .collect();
        State::from_flags(&flags)
    }

    /// A resolved box for a class on the default slot, in light mode, with an idle root.
    fn box_of(extra: &str) -> BoxStyle {
        resolve_box("", "root", "", extra, &idle(), &idle(), &light())
    }

    /// A resolved box with the caller's state and root state.
    fn box_in(extra: &str, state: &State, root: &State, env: &Env) -> BoxStyle {
        resolve_box("", "root", "", extra, state, root, env)
    }

    fn text_of(extra: &str) -> TextStyle {
        resolve_text("", "root", "", extra, &idle(), &idle(), &light())
    }

    fn palette_pair(palette: &str, shade: u16) -> Pair {
        ramp_at(palette, shade).expect("the palette and shade exist")
    }

    fn role_colour(name: &str) -> Pair {
        role(name).expect("the role exists")
    }

    fn classify(token: &str) -> Result<Rule, Problem> {
        parse_class(token, &Ctx { palette: None })
    }

    fn is_known(token: &str) -> bool {
        classify(token).is_ok()
    }

    #[test]
    fn p_4_is_sixteen_pixels_on_every_side() {
        let style = box_of("p-4");
        assert_eq!(
            [
                style.padding_left,
                style.padding_top,
                style.padding_right,
                style.padding_bottom
            ],
            [16.0; 4]
        );
    }

    #[test]
    fn elevated_background_is_the_role_in_each_theme() {
        let day = box_of("bg-elevated");
        let night = resolve_box(
            "",
            "root",
            "",
            "bg-elevated",
            &idle(),
            &idle(),
            &Env {
                dark: true,
                ..light()
            },
        );
        assert_ne!(day.background, night.background);
        let (role_light, role_dark) = role_colour("surface-raised");
        assert_eq!(day.background, role_light);
        assert_eq!(night.background, role_dark);
    }

    #[test]
    fn hover_applies_only_while_hovered() {
        let hovered = with(&["hover"]);
        let resting = box_in("hover:bg-primary-600", &idle(), &idle(), &light());
        let over = box_in("hover:bg-primary-600", &hovered, &idle(), &light());
        assert_eq!(resting.background, transparent());
        assert_eq!(over.background, palette_pair("primary", 600).0);
        assert_eq!(over.background, Color::from_rgb_u8(22, 89, 196));
    }

    #[test]
    fn a_later_class_wins() {
        let style = box_of("p-2 p-4");
        assert_eq!(style.padding_left, 16.0);
    }

    #[test]
    fn important_beats_a_later_class() {
        let style = box_of("p-0! p-4");
        assert_eq!(style.padding_left, 0.0);
    }

    #[test]
    fn colour_alpha_is_a_percentage() {
        let style = box_of("bg-primary/10");
        assert_eq!(style.background.alpha(), 26);
        assert_eq!(style.background.red(), 13);
    }

    #[test]
    fn rounded_t_none_keeps_the_bottom_radii() {
        let style = box_of("rounded rounded-t-none");
        assert_eq!(style.radius_top_left, 0.0);
        assert_eq!(style.radius_top_right, 0.0);
        assert_eq!(style.radius_bottom_left, 4.0);
        assert_eq!(style.radius_bottom_right, 4.0);
    }

    #[test]
    fn button_root_uses_the_control_token_and_primary() {
        let variants = "variant=solid color=primary size=md";
        let idle_style = resolve_box("button", "root", variants, "", &idle(), &idle(), &light());
        assert_eq!(idle_style.height, 34.0);
        assert_eq!(idle_style.background, Color::from_rgb_u8(13, 127, 255));
        let hovered = with(&["hover"]);
        let over = resolve_box("button", "root", variants, "", &hovered, &idle(), &light());
        assert_eq!(over.background, Color::from_rgb_u8(22, 89, 196));
    }

    #[test]
    fn the_caller_extra_overrides_the_theme() {
        let style = resolve_box(
            "button",
            "root",
            "variant=solid size=md",
            "rounded-full",
            &idle(),
            &idle(),
            &light(),
        );
        assert_eq!(style.radius_top_left, 9999.0);
        assert_eq!(style.radius_bottom_right, 9999.0);
    }

    #[test]
    fn card_outline_root_has_its_ring() {
        let style = resolve_box(
            "card",
            "root",
            "variant=outline",
            "",
            &idle(),
            &idle(),
            &light(),
        );
        assert_eq!(style.outline_width, 1.0);
        let (focus, _) = role_colour("focus");
        assert_eq!(style.outline_color, focus);
    }

    #[test]
    fn kebab_slot_and_key_names_match_the_web_spelling() {
        assert!(same_name("leading-icon", "leadingIcon"));
        assert!(same_name("field-group", "fieldGroup"));
        assert!(!same_name("label", "leadingIcon"));
        let kebab = resolve_text("button", "leading-icon", "", "", &idle(), &idle(), &light());
        let camel = resolve_text("button", "leadingIcon", "", "", &idle(), &idle(), &light());
        assert_eq!(kebab, camel);
    }

    #[test]
    fn a_slot_inherits_the_root_text_colour() {
        let variants = "variant=solid color=primary";
        let root = resolve_text("button", "root", variants, "", &idle(), &idle(), &light());
        let label = resolve_text("button", "label", variants, "", &idle(), &idle(), &light());
        assert_eq!(label.color, root.color);
        let ink = text_of("");
        assert_ne!(label.color, ink.color);
    }

    #[test]
    fn zoom_doubles_padding() {
        let zoomed = Env {
            zoom: 2.0,
            ..light()
        };
        let style = box_in("p-4", &idle(), &idle(), &zoomed);
        assert_eq!(style.padding_left, 32.0);
    }

    #[test]
    #[ignore = "benchmark: run with --ignored --nocapture"]
    fn bench_500_buttons() {
        let env = light();
        let variants = "variant=solid color=primary size=md";
        let start = std::time::Instant::now();
        let cold = resolve_box("button", "root", variants, "", &idle(), &idle(), &env);
        let cold_time = start.elapsed();
        std::hint::black_box(cold);

        let start = std::time::Instant::now();
        for index in 0..500 {
            let state = State::from_flags(&[index % 2 == 0, index % 3 == 0]);
            std::hint::black_box(resolve_box(
                "button",
                "root",
                variants,
                "",
                &state,
                &idle(),
                &env,
            ));
        }
        let warm = start.elapsed();
        println!("cold first call: {} ns", cold_time.as_nanos());
        println!("warm, 500 calls: {} ns per call", warm.as_nanos() / 500);
    }

    // Families

    #[test]
    fn negative_margin_and_margin_sides() {
        let style = box_of("-mt-2 mx-1");
        assert_eq!(style.margin[0], -8.0);
        assert_eq!(style.margin[1], 4.0);
        assert_eq!(style.margin[3], 4.0);
        // AvatarGroup's overlap: a negative end margin on the half-step scale.
        assert_eq!(box_of("-me-2.5").margin[1], -10.0);
    }

    #[test]
    fn gap_and_space_set_the_spacing() {
        assert_eq!(box_of("gap-2").spacing, 8.0);
        assert_eq!(box_of("space-y-3").spacing, 12.0);
    }

    #[test]
    fn sizes_and_fractions() {
        let sized = box_of("size-4");
        assert_eq!((sized.width, sized.height), (16.0, 16.0));
        let half = box_of("w-1/2");
        assert_eq!(half.width_fraction, 0.5);
        assert!(!half.fill_width);
        assert!(box_of("w-full").fill_width);
        assert!(box_of("size-full").fill_height);
    }

    #[test]
    fn container_scale_is_max_width() {
        assert_eq!(box_of("max-w-md").max_width, 448.0);
        assert_eq!(box_of("max-w-none").max_width, 0.0);
    }

    #[test]
    fn an_app_config_string_changes_a_slot() {
        let plain = resolve_box("button", "root", "", "", &idle(), &idle(), &light());
        configure(r#"{"ui":{"button":{"root":"w-64"}},"icons":{"check":"set:lucide-check"}}"#)
            .expect("the config has the shared shape");
        let configured = resolve_box("button", "root", "", "", &idle(), &idle(), &light());
        assert_ne!(plain.width, configured.width);
        assert_eq!(configured.width, 256.0);
        // The caller's classes still come after the app config: `class` wins over it.
        let overridden = resolve_box("button", "root", "", "w-32", &idle(), &idle(), &light());
        assert_eq!(overridden.width, 128.0);
        configure("{}").expect("an empty config clears the layer");
        let cleared = resolve_box("button", "root", "", "", &idle(), &idle(), &light());
        assert_eq!(cleared.width, plain.width);
    }

    #[test]
    fn an_invalid_app_config_is_an_error() {
        assert!(configure("{not json").is_err());
        assert!(configure("3").is_err());
        assert!(configure(r#"{"ui":{"button":"w-64"}}"#).is_err());
        configure("{}").expect("an empty config is valid");
    }

    #[test]
    fn an_unknown_component_or_slot_is_ignored() {
        configure(
            r#"{"ui":{"no-such-component":{"root":"w-64"},"button":{"no-such-slot":"w-64"}}}"#,
        )
        .expect("the shape is valid");
        APP_CONFIG.with_borrow(|config| {
            assert!(!config.ui.contains_key("no-such-component"));
            assert!(config.ui.get("button").is_some_and(BTreeMap::is_empty));
        });
        let style = resolve_box(
            "no-such-component",
            "root",
            "",
            "",
            &idle(),
            &idle(),
            &light(),
        );
        assert_eq!(style.width, 0.0);
        configure("{}").expect("an empty config is valid");
    }

    #[test]
    fn aspect_ratio_fills_the_missing_side() {
        let style = box_of("w-32 aspect-video");
        assert!((style.aspect_ratio - 16.0 / 9.0).abs() < 1e-4);
        assert!((style.height - 72.0).abs() < 0.01);
    }

    #[test]
    fn arbitrary_length_and_hex_colour() {
        let style = box_of("w-[336px] bg-[#abc]");
        assert_eq!(style.width, 336.0);
        assert_eq!(style.background, Color::from_rgb_u8(170, 187, 204));
    }

    #[test]
    fn arbitrary_rem_and_percent() {
        assert_eq!(box_of("p-[1.5rem]").padding_left, 24.0);
        assert_eq!(box_of("w-[50%]").width_fraction, 0.5);
    }

    #[test]
    fn border_sides_and_colour() {
        let style = box_of("border-x-2 border-tone");
        assert_eq!(style.border_sides, [0.0, 2.0, 0.0, 2.0]);
        assert_eq!(style.border_width, 2.0);
        let plain = box_of("border border-x-primary");
        assert_eq!(plain.border_sides, [1.0; 4]);
    }

    #[test]
    fn separator_compounds_set_thickness_and_margin() {
        let variants = "orientation=horizontal color=primary size=md type=solid position=center";
        let rule = resolve_box(
            "separator",
            "border",
            variants,
            "",
            &idle(),
            &idle(),
            &light(),
        );
        assert_eq!(rule.border_sides, [3.0, 0.0, 0.0, 0.0]);
        let middle = resolve_box(
            "separator",
            "container",
            variants,
            "",
            &idle(),
            &idle(),
            &light(),
        );
        assert_eq!(middle.margin, [0.0, 12.0, 0.0, 12.0]);
        let vertical = "orientation=vertical color=primary size=md type=solid position=center";
        let rule = resolve_box(
            "separator",
            "border",
            vertical,
            "",
            &idle(),
            &idle(),
            &light(),
        );
        assert_eq!(rule.border_sides, [0.0, 0.0, 0.0, 3.0]);
    }

    #[test]
    fn kbd_min_width_and_label_leading() {
        let key = resolve_box(
            "kbd",
            "root",
            "variant=outline color=primary size=md",
            "",
            &idle(),
            &idle(),
            &light(),
        );
        assert_eq!((key.min_width, key.height), (20.0, 20.0));
        let label = resolve_text("label", "root", "size=md", "", &idle(), &idle(), &light());
        assert_eq!((label.font_size, label.line_height), (14.0, 14.0));
    }

    #[test]
    fn corner_groups_cover_their_corners() {
        let style = box_of("rounded-tl-lg rounded-b-xl");
        assert_eq!(style.radius_top_left, 8.0);
        assert_eq!(style.radius_top_right, 0.0);
        assert_eq!(style.radius_bottom_right, 12.0);
        assert_eq!(style.radius_bottom_left, 12.0);
    }

    #[test]
    fn outline_ring_offset_and_inset() {
        let style = box_of("ring-2 ring-offset-2");
        assert_eq!(style.outline_width, 2.0);
        assert_eq!(style.outline_offset, 2.0);
        let inset = box_of("ring-2 ring-inset");
        assert_eq!(inset.outline_offset, -2.0);
        let none = box_of("outline-none");
        assert_eq!(none.outline_width, 0.0);
    }

    #[test]
    fn text_size_and_type_style_and_weight() {
        let style = text_of("text-sm font-semibold");
        assert_eq!(style.font_size, 14.0);
        assert_eq!(style.font_weight, 600);
        let body = text_of("text-body");
        assert_eq!(body.font_size, 14.0);
        assert_eq!(body.line_height, 20.0);
        assert_eq!(text_of("text-[11px]").font_size, 11.0);
    }

    #[test]
    fn family_and_leading() {
        let mono = text_of("font-mono leading-tight");
        assert_eq!(mono.font_family, "JetBrains Mono");
        assert_eq!(mono.line_height, 1.25 * 14.0);
        // `leading-*` wins over a `text-*` size's line height in either order.
        assert_eq!(text_of("leading-none text-sm").line_height, 14.0);
        assert_eq!(text_of("text-sm leading-none").line_height, 14.0);
        // `tracking` is shared: `tracking-wider` is 0.05em, so 0.7px at 14px.
        assert!((text_of("tracking-wider").letter_spacing - 0.7).abs() < 1e-4);
    }

    #[test]
    fn text_case_align_and_overflow() {
        let style = text_of("uppercase text-center truncate");
        assert!(style.uppercase);
        assert_eq!(style.horizontal_alignment, TextAlign::Center);
        assert_eq!(style.wrap, Wrap::NoWrap);
        assert_eq!(style.overflow, Overflow::Elide);
    }

    #[test]
    fn shadow_takes_the_dominant_layer() {
        let style = box_of("shadow-md");
        assert_eq!(style.shadow_blur, 6.0);
        assert_eq!(style.shadow_offset_y, 4.0);
        assert_eq!(box_of("shadow-none").shadow_blur, 0.0);
    }

    #[test]
    fn opacity_and_backdrop_blur() {
        assert_eq!(box_of("opacity-50").opacity, 0.5);
        assert_eq!(box_of("backdrop-blur-md").backdrop_blur, 12.0);
    }

    #[test]
    fn visibility_hides_the_box_and_the_text() {
        let style = box_of("hidden");
        assert!(!style.visible);
        let text = text_of("sr-only");
        assert!(!text.visible);
        assert!(box_of("hidden visible").visible);
    }

    #[test]
    fn alignment_and_flex_children() {
        let style = box_of("justify-between items-center self-end flex-col");
        assert_eq!(style.alignment, Align::SpaceBetween);
        assert_eq!(style.cross_alignment, Align::Center);
        assert_eq!(style.align_self, Some(Align::End));
        assert!(style.column);
        let grow = box_of("flex-1");
        assert_eq!((grow.flex_grow, grow.flex_shrink), (1.0, 1.0));
        assert_eq!(box_of("shrink-0").flex_shrink, 0.0);
    }

    #[test]
    fn overflow_cursor_and_stacking() {
        let style = box_of("overflow-hidden cursor-pointer z-10 pointer-events-none");
        assert!(style.clip_x && style.clip_y);
        assert_eq!(style.cursor, "pointer");
        assert_eq!(style.z_index, 10);
        assert!(!style.pointer_events);
        assert_eq!(box_of("-z-[1]").z_index, -1);
    }

    #[test]
    fn transition_and_transforms() {
        let style = box_of("duration-200 ease-out translate-x-4 rotate-90 scale-110 origin-top");
        assert_eq!(style.transition_ms, 200.0);
        assert_eq!(style.transition_ease, [0.0, 0.0, 0.2, 1.0]);
        assert_eq!(style.translate[0], 16.0);
        assert_eq!(style.rotate, 90.0);
        assert!((style.scale - 1.1).abs() < 1e-6);
        assert_eq!(style.transform_origin, [0.5, 0.0]);
    }

    #[test]
    fn fill_and_stroke() {
        let style = box_of("fill-ink stroke-2 stroke-primary");
        assert_eq!(style.fill, role_colour("ink").0);
        assert_eq!(style.stroke, palette_pair("primary", 500).0);
        assert_eq!(style.stroke_width, 2.0);
    }

    #[test]
    fn margin_sides_and_gap_do_not_touch_the_padding() {
        let style = box_of("m-2 p-4");
        assert_eq!(style.padding_left, 16.0);
        assert_eq!(style.margin, [8.0; 4]);
    }

    // Colour

    #[test]
    fn roles_intents_and_keywords() {
        assert_eq!(
            box_of("bg-surface-raised").background,
            role_colour("surface-raised").0
        );
        assert_eq!(
            box_of("bg-default").background,
            role_colour("surface-base").0
        );
        assert_eq!(text_of("text-current").color, role_colour("ink").0);
        assert_eq!(box_of("bg-transparent").background.alpha(), 0);
    }

    #[test]
    fn palette_ramps_and_bare_shade() {
        assert_eq!(
            box_of("bg-primary").background,
            palette_pair("primary", 500).0
        );
        assert_eq!(
            box_of("bg-primary-300").background,
            palette_pair("primary", 300).0
        );
    }

    #[test]
    fn tone_follows_the_color_variant() {
        let style = resolve_text(
            "",
            "root",
            "color=primary",
            "text-tone",
            &idle(),
            &idle(),
            &light(),
        );
        assert_eq!(style.color, palette_pair("primary", 600).0);
        let warning = resolve_box(
            "",
            "root",
            "color=warning",
            "bg-tone-hover",
            &idle(),
            &idle(),
            &light(),
        );
        assert_eq!(warning.background, palette_pair("warning", 600).0);
        let none = box_of("bg-tone");
        assert_eq!(none.background.alpha(), 0);
    }

    #[test]
    fn tone_alpha_and_color_auto_is_the_default_palette() {
        let variants = "variant=solid color=auto size=md";
        let auto = resolve_box("button", "root", variants, "", &idle(), &idle(), &light());
        let primary = resolve_box(
            "button",
            "root",
            "variant=solid color=primary size=md",
            "",
            &idle(),
            &idle(),
            &light(),
        );
        assert_eq!(auto.background, primary.background);
        let soft = resolve_box(
            "",
            "root",
            "color=primary",
            "bg-tone/10",
            &idle(),
            &idle(),
            &light(),
        );
        assert_eq!(soft.background.alpha(), 26);
    }

    #[test]
    fn var_rl_bg_is_the_tone_of_the_palette() {
        let style = resolve_box(
            "",
            "root",
            "color=primary",
            "border-[var(--rl-bg)]",
            &idle(),
            &idle(),
            &light(),
        );
        assert_eq!(style.border_color, palette_pair("primary", 500).0);
    }

    // Modifiers and states

    #[test]
    fn a_state_chain_needs_every_state() {
        let both = with(&["hover", "disabled"]);
        let hover_only = with(&["hover"]);
        let class = "hover:disabled:p-4";
        assert_eq!(box_in(class, &both, &idle(), &light()).padding_left, 16.0);
        assert_eq!(
            box_in(class, &hover_only, &idle(), &light()).padding_left,
            0.0
        );
    }

    #[test]
    fn group_state_reads_the_root() {
        let root_hovered = with(&["hover"]);
        let part_hovered = with(&["hover"]);
        let class = "group-hover:p-4";
        assert_eq!(
            box_in(class, &idle(), &root_hovered, &light()).padding_left,
            16.0
        );
        assert_eq!(
            box_in(class, &part_hovered, &idle(), &light()).padding_left,
            0.0
        );
        assert_eq!(box_in(class, &idle(), &idle(), &light()).padding_left, 0.0);
    }

    #[test]
    fn new_states_are_modifiers() {
        let selected = with(&["selected", "focus-visible"]);
        let style = box_in(
            "selected:focus-visible:bg-primary",
            &selected,
            &idle(),
            &light(),
        );
        assert_eq!(style.background, palette_pair("primary", 500).0);
        let loading = with(&["loading"]);
        assert_eq!(
            box_in("loading:opacity-50", &loading, &idle(), &light()).opacity,
            0.5
        );
    }

    #[test]
    fn dark_selects_the_dark_colour() {
        let dark = Env {
            dark: true,
            ..light()
        };
        assert_ne!(
            box_in("dark:bg-ink", &idle(), &idle(), &light()).background,
            box_in("dark:bg-ink", &idle(), &idle(), &dark).background
        );
        assert_eq!(
            box_in("dark:bg-ink", &idle(), &idle(), &dark).background,
            role_colour("ink").1
        );
    }

    #[test]
    fn breakpoints_read_the_viewport_width() {
        let at = |width: f32| Env {
            viewport_width: width,
            ..light()
        };
        assert_eq!(
            box_in("sm:p-4", &idle(), &idle(), &at(600.0)).padding_left,
            0.0
        );
        assert_eq!(
            box_in("sm:p-4", &idle(), &idle(), &at(700.0)).padding_left,
            16.0
        );
        assert_eq!(
            box_in("md:p-4", &idle(), &idle(), &at(700.0)).padding_left,
            0.0
        );
        assert_eq!(
            box_in("md:p-4", &idle(), &idle(), &at(800.0)).padding_left,
            16.0
        );
    }

    #[test]
    fn motion_reduce_reads_the_environment() {
        let reduced = Env {
            reduced_motion: true,
            ..light()
        };
        let class = "motion-reduce:duration-300";
        assert_eq!(
            box_in(class, &idle(), &idle(), &reduced).transition_ms,
            300.0
        );
        assert_eq!(box_in(class, &idle(), &idle(), &light()).transition_ms, 0.0);
    }

    #[test]
    fn the_state_bit_follows_the_table_order() {
        let flags: Vec<bool> = STATES
            .iter()
            .map(|state| state.ui_state == "hovered")
            .collect();
        assert_eq!(State::from_flags(&flags), with(&["hover"]));
    }

    // Merge

    #[test]
    fn a_side_group_is_overridden_by_the_whole_padding_later() {
        assert_eq!(box_of("px-2 p-4").padding_left, 16.0);
        assert_eq!(box_of("p-4 px-2").padding_left, 8.0);
        assert_eq!(box_of("p-4 px-2").padding_top, 16.0);
    }

    #[test]
    fn important_wins_over_a_later_plain_class_in_any_group() {
        let style = box_of("bg-primary! bg-ink");
        assert_eq!(style.background, palette_pair("primary", 500).0);
    }

    #[test]
    fn the_same_group_in_another_modifier_set_is_kept() {
        let hovered = with(&["hover"]);
        let class = "p-2 hover:p-6";
        assert_eq!(box_in(class, &idle(), &idle(), &light()).padding_left, 8.0);
        assert_eq!(
            box_in(class, &hovered, &idle(), &light()).padding_left,
            24.0
        );
    }

    #[test]
    fn an_important_class_in_a_modifier_set_wins_over_the_plain_one() {
        let hovered = with(&["hover"]);
        let style = box_in("hover:p-6! hover:p-2", &hovered, &idle(), &light());
        assert_eq!(style.padding_left, 24.0);
    }

    // Unknown, web-only and debug logging

    #[test]
    fn classes_are_known_web_only_or_unknown() {
        assert!(is_known("p-4"));
        assert!(is_known("hover:bg-primary-600"));
        assert_eq!(check_token("animate-spin"), Some(Problem::WebOnly));
        assert_eq!(
            check_token("data-[state=open]:p-4"),
            Some(Problem::WebModifier("data-[state=open]".to_owned()))
        );
        assert_eq!(check_token("bg-[length:200%_100%]"), Some(Problem::WebOnly));
        assert_eq!(check_token("flarp-2"), Some(Problem::Unknown));
        assert_eq!(
            check_token("p-4:"),
            Some(Problem::UnknownModifier("p-4".to_owned()))
        );
    }

    #[test]
    fn check_token_accepts_the_shared_subset() {
        for token in [
            "p-4",
            "rounded-md",
            "bg-elevated",
            "text-primary-500",
            "w-[336px]",
            "hover:bg-primary-600",
            "dark:p-4",
            "p-4!",
        ] {
            assert_eq!(check_token(token), None, "{token}");
        }
    }

    #[test]
    fn check_token_reports_each_problem() {
        assert_eq!(check_token("shadow-red-500"), Some(Problem::WebOnly));
        assert_eq!(check_token("zzz-9"), Some(Problem::Unknown));
        assert_eq!(
            check_token("hovr:p-4"),
            Some(Problem::UnknownModifier("hovr".to_owned()))
        );
        assert_eq!(
            check_token("has-checked:p-4"),
            Some(Problem::WebModifier("has-checked".to_owned()))
        );
        assert_eq!(check_token("!p-4"), Some(Problem::BangPrefix));
    }

    #[test]
    fn check_token_agrees_with_the_resolver_on_the_tables() {
        // Every web-only and unknown token the resolver skips is reported, and nothing it resolves is.
        for token in [
            "aria-selected:p-4",
            "data-[state=open]:p-4",
            "animate-spin",
            "flarp-2",
            "!p-4",
        ] {
            assert!(check_token(token).is_some(), "{token}");
            assert!(!is_known(token), "{token}");
        }
    }

    #[test]
    fn the_newly_shared_families_resolve() {
        assert!(is_known("tracking-wide"));
        assert!(is_known("text-balance"));
        assert!(is_known("text-wrap"));
        assert!(is_known("text-nowrap"));
        assert!(is_known("whitespace-nowrap"));
        assert!(is_known("overflow-x-hidden"));
        assert!(is_known("overflow-y-auto"));
        assert!(is_known("basis-4"));
        assert!(is_known("basis-full"));
        assert!(is_known("line-clamp-2"));
        assert!(is_known("italic"));
        assert!(is_known("underline"));
        assert!(is_known("line-through"));
        assert!(is_known("stroke-2"));
        assert!(is_known("stroke-primary"));
        assert!(is_known("fill-ink"));
    }

    #[test]
    fn the_newly_shared_utilities_take_their_values() {
        assert!((text_of("tracking-wide").letter_spacing - 0.35).abs() < 1e-4);
        assert_eq!(text_of("whitespace-nowrap").wrap, Wrap::NoWrap);
        assert_eq!(text_of("text-nowrap").wrap, Wrap::NoWrap);
        assert_eq!(text_of("text-balance").wrap, Wrap::WordWrap);
        assert_eq!(text_of("line-clamp-2").line_clamp, 2);
        assert!(text_of("italic").italic);
        assert!(text_of("underline").underline);
        assert!(text_of("line-through").line_through);
        assert!(!text_of("underline no-underline").underline);
        let clipped = box_of("overflow-x-hidden overflow-y-auto");
        assert!(clipped.clip_x && !clipped.clip_y);
        assert_eq!(box_of("basis-4").flex_basis, 16.0);
        assert_eq!(box_of("basis-full").flex_basis_fraction, 1.0);
    }

    #[test]
    fn the_variable_form_is_web_only() {
        assert_eq!(
            check_token("max-w-(--rl-container)"),
            Some(Problem::WebOnly)
        );
        assert_eq!(
            check_token("max-w-[var(--rl-container)]"),
            Some(Problem::WebOnly)
        );
    }

    #[test]
    fn the_control_and_header_sizes_resolve() {
        assert_eq!(box_of("h-control-md").height, 34.0);
        assert_eq!(box_of("h-header").height, 64.0);
        assert_eq!(box_of("min-h-control-lg").min_height, 40.0);
        assert_eq!(box_of("pt-header").padding_top, 64.0);
    }

    #[test]
    fn a_web_only_modifier_skips_the_class() {
        assert_eq!(
            check_token("peer-checked:p-4"),
            Some(Problem::WebModifier("peer-checked".to_owned()))
        );
        assert!(classify("md:p-4").is_ok());
        assert_eq!(
            check_token("2xl:p-4"),
            Some(Problem::UnknownModifier("2xl".to_owned()))
        );
    }

    #[test]
    fn the_template_matcher_covers_the_web_forms() {
        assert!(template_matches("has-*", "has-checked"));
        assert!(template_matches("data-[<other>]", "data-[state=open]"));
        assert!(template_matches("[&...]", "[&>*]"));
        assert!(template_matches("max-<viewport>", "max-md"));
        assert!(!template_matches("max-<viewport>", "max-"));
    }

    #[test]
    fn the_regex_subset_matches_the_web_patterns() {
        assert!(regex_matches(
            r"^grid-cols-(\d+|none|subgrid)$",
            "grid-cols-3"
        ));
        assert!(!regex_matches(
            r"^grid-cols-(\d+|none|subgrid)$",
            "grid-cols-x"
        ));
        assert!(regex_matches(
            r"^bg-gradient-to-[trbl]{1,2}$",
            "bg-gradient-to-tr"
        ));
        assert!(!regex_matches(
            r"^bg-gradient-to-[trbl]{1,2}$",
            "bg-gradient-to-trbltrbl"
        ));
        assert!(regex_matches(r"^(rl-[\w-]+|group|peer)$", "rl-card-root"));
    }

    /// Every class of every slot of every theme: the base, each variant value and each compound. The shared classes
    /// parse, and the rest are web-only. Nothing is unknown.
    #[test]
    fn every_theme_parses_with_no_unknown_utilities() {
        let mut unknown = Vec::new();
        let mut checked = 0usize;
        for theme in THEMES {
            for slot in theme.slots {
                let mut classes: Vec<&str> = Vec::new();
                for (entry_slot, list) in theme.base {
                    if same_name(entry_slot, slot) {
                        classes.push(*list);
                    }
                }
                for (_, values) in theme.variants {
                    for (_, slot_classes) in values.iter() {
                        for (entry_slot, list) in slot_classes.iter() {
                            if same_name(entry_slot, slot) {
                                classes.push(*list);
                            }
                        }
                    }
                }
                for compound in theme.compound {
                    for (entry_slot, list) in compound.class {
                        if same_name(entry_slot, slot) {
                            classes.push(*list);
                        }
                    }
                }
                for list in classes {
                    for token in list.split_whitespace() {
                        checked += 1;
                        if matches!(classify(token), Err(problem) if !problem.is_web()) {
                            unknown.push(format!("{}/{}: {token}", theme.name, slot));
                        }
                    }
                }
            }
        }
        assert!(checked > 0, "the themes have classes");
        assert!(
            unknown.is_empty(),
            "{} unknown utilities in {} classes, first: {:?}",
            unknown.len(),
            checked,
            &unknown[..unknown.len().min(20)]
        );
    }

    #[test]
    fn every_theme_resolves_its_default_variants() {
        for theme in THEMES {
            let Some(slot) = theme.slots.first() else {
                continue;
            };
            let style = resolve_box(theme.name, slot, "", "", &idle(), &idle(), &light());
            assert!(style.opacity.is_finite(), "theme {} resolves", theme.name);
        }
    }
}
