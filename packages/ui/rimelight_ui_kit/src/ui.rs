//! The shared utility language on Slint (`packages/design/README.md` section 4.3): the `ui` and `class` strings a
//! component passes to `Ui.box` and `Ui.text`, resolved to the lengths and colours the window draws.
//!
//! A component asks for one slot of its theme. Its classes apply in this order, later wins per property: the theme's
//! base classes for the slot, each variant's classes for the slot, the matching compound variants, then the caller's
//! `extra` classes. A `!` prefix makes a class important and beats any later non-important class. Modifiers (`hover:`,
//! `dark:`, `md:` and the rest) gate a class on the state and environment.
//!
//! Parsing runs once per `(component, slot, variants, extra)` and is cached per thread. A state change costs one cached
//! lookup and a fold over the parsed rules. Unknown utilities and modifiers are skipped, and in debug builds each one is
//! logged to stderr once.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use rimelight_design::Rgba;
use rimelight_design::tokens::ROLES;
use slint::Color;

mod palette;
mod themes;

use palette::{RAMPS, Ramp};
use themes::{THEMES, Theme};

/// A colour as (light, dark). The fold picks one by `Env::dark`.
type Pair = (Color, Color);

/// The interaction and data state that the state modifiers test.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct State {
    pub hovered: bool,
    pub pressed: bool,
    pub focus_visible: bool,
    pub disabled: bool,
    pub selected: bool,
    pub open: bool,
    pub checked: bool,
    pub invalid: bool,
    pub first: bool,
    pub last: bool,
}

/// The window environment: the theme (`dark:`), the interface zoom and text scale (every length and font size), and the
/// viewport width (`sm:` to `xl:`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Env {
    pub dark: bool,
    pub zoom: f32,
    pub text_scale: f32,
    pub viewport_width: f32,
}

impl Default for Env {
    fn default() -> Self {
        Self {
            dark: false,
            zoom: 1.0,
            text_scale: 1.0,
            viewport_width: 1280.0,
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

/// The resolved look of a box: fill, border, radii, padding, gap, size, outline (ring), shadow, opacity, visibility and
/// the alignment of the box's own layout. Lengths are logical pixels already multiplied by the zoom. A length of 0 in
/// `width`, `height`, `min-*` and `max-*` means not set.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoxStyle {
    pub background: slint::Color,
    pub border_color: slint::Color,
    pub border_width: f32,
    pub radius_top_left: f32,
    pub radius_top_right: f32,
    pub radius_bottom_left: f32,
    pub radius_bottom_right: f32,
    pub padding_left: f32,
    pub padding_top: f32,
    pub padding_right: f32,
    pub padding_bottom: f32,
    pub spacing: f32,
    pub fill_width: bool,
    pub fill_height: bool,
    pub width: f32,
    pub height: f32,
    pub min_width: f32,
    pub min_height: f32,
    pub max_width: f32,
    pub max_height: f32,
    pub outline_color: slint::Color,
    pub outline_width: f32,
    pub outline_offset: f32,
    pub shadow_color: slint::Color,
    pub shadow_blur: f32,
    pub shadow_offset_y: f32,
    pub opacity: f32,
    pub visible: bool,
    pub alignment: Align,
    pub cross_alignment: Align,
}

/// The resolved look of text: colour, size, weight, tracking, line height, wrap, overflow, transform and alignment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub color: slint::Color,
    pub font_size: f32,
    pub font_weight: i32,
    pub letter_spacing: f32,
    pub line_height: f32,
    pub wrap: Wrap,
    pub overflow: Overflow,
    pub uppercase: bool,
    pub horizontal_alignment: TextAlign,
    pub visible: bool,
}

/// Resolves the box style of one theme slot of a component. `variants` is `"key=value key=value"`; missing keys take the
/// theme's default variants. `extra` is the caller's utility string for the slot.
pub fn resolve_box(
    component: &str,
    slot: &str,
    variants: &str,
    extra: &str,
    state: &State,
    env: &Env,
) -> BoxStyle {
    let rules = rules_for(component, slot, variants, extra, false);
    fold(&rules, state, env).into_box()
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
    env: &Env,
) -> TextStyle {
    let rules = rules_for(component, slot, variants, extra, true);
    fold(&rules, state, env).into_text()
}

// State bits, one per modifier, so a rule's conditions are one mask test.
const HOVERED: u16 = 1;
const PRESSED: u16 = 2;
const FOCUS_VISIBLE: u16 = 4;
const DISABLED: u16 = 8;
const SELECTED: u16 = 16;
const OPEN: u16 = 32;
const CHECKED: u16 = 64;
const INVALID: u16 = 128;
const FIRST: u16 = 256;
const LAST: u16 = 512;

// Edge and corner masks for padding and radius.
const EDGE_LEFT: u8 = 1;
const EDGE_TOP: u8 = 2;
const EDGE_RIGHT: u8 = 4;
const EDGE_BOTTOM: u8 = 8;
const ALL_EDGES: u8 = 15;
const CORNER_TL: u8 = 1;
const CORNER_TR: u8 = 2;
const CORNER_BL: u8 = 4;
const CORNER_BR: u8 = 8;
const ALL_CORNERS: u8 = 15;

/// The default text size: the `text-sm` token (body, 14 px).
const TEXT_SM: f32 = 14.0;

/// One parsed property assignment. Lengths are in logical pixels before the zoom; the fold multiplies them.
#[derive(Clone, Copy)]
enum Op {
    Background(Pair),
    BorderColor(Pair),
    BorderWidth(f32),
    Radius(u8, f32),
    Padding(u8, f32),
    Spacing(f32),
    FillWidth,
    FillHeight,
    Width(f32),
    Height(f32),
    MinWidth(f32),
    MinHeight(f32),
    MaxWidth(f32),
    MaxHeight(f32),
    Aspect,
    OutlineColor(Pair),
    OutlineWidth(f32),
    OutlineOffset(f32),
    Inset,
    /// Colour, blur and vertical offset. `None` removes the shadow.
    Shadow(Option<(Pair, f32, f32)>),
    Opacity(f32),
    Visible(bool),
    Justify(Align),
    Items(Align),
    TextColor(Pair),
    FontSize(f32),
    FontWeight(i32),
    /// Letter spacing in em, resolved against the final font size.
    Tracking(f32),
    /// Line height as a multiple of the final font size.
    Leading(f32),
    Wrap(Wrap),
    Overflow(Overflow),
    Uppercase(bool),
    TextAlign(TextAlign),
}

/// A parsed class: its state and environment conditions, its importance and what it assigns.
struct Rule {
    req: u16,
    dark: bool,
    min_width: f32,
    important: bool,
    ops: Vec<Op>,
}

impl Rule {
    fn applies(&self, bits: u16, env: &Env) -> bool {
        (bits & self.req) == self.req
            && (!self.dark || env.dark)
            && env.viewport_width >= self.min_width
    }
}

/// The conditions a modifier list builds up.
#[derive(Default)]
struct Conds {
    req: u16,
    dark: bool,
    min_width: f32,
}

/// The values of a rule fold: the box and text being built, plus the pending values that depend on the final font size.
struct Acc {
    dark: bool,
    zoom: f32,
    text_scale: f32,
    inset: bool,
    aspect: bool,
    outline_offset: Option<f32>,
    tracking: Option<f32>,
    leading: Option<f32>,
    b: BoxStyle,
    t: TextStyle,
}

impl Acc {
    fn new(env: &Env) -> Self {
        Self {
            dark: env.dark,
            zoom: env.zoom,
            text_scale: env.text_scale,
            inset: false,
            aspect: false,
            outline_offset: None,
            tracking: None,
            leading: None,
            b: box_default(),
            t: TextStyle {
                color: transparent(),
                font_size: TEXT_SM * env.zoom * env.text_scale,
                font_weight: 400,
                letter_spacing: 0.0,
                line_height: 0.0,
                wrap: Wrap::WordWrap,
                overflow: Overflow::Clip,
                uppercase: false,
                horizontal_alignment: TextAlign::Left,
                visible: true,
            },
        }
    }

    fn apply(&mut self, op: Op) {
        let z = self.zoom;
        match op {
            Op::Background(pair) => self.b.background = pick(pair, self.dark),
            Op::BorderColor(pair) => self.b.border_color = pick(pair, self.dark),
            Op::BorderWidth(px) => self.b.border_width = px * z,
            Op::Radius(corners, px) => {
                let v = px * z;
                if (corners & CORNER_TL) != 0 {
                    self.b.radius_top_left = v;
                }
                if (corners & CORNER_TR) != 0 {
                    self.b.radius_top_right = v;
                }
                if (corners & CORNER_BL) != 0 {
                    self.b.radius_bottom_left = v;
                }
                if (corners & CORNER_BR) != 0 {
                    self.b.radius_bottom_right = v;
                }
            }
            Op::Padding(edges, px) => {
                let v = px * z;
                if (edges & EDGE_LEFT) != 0 {
                    self.b.padding_left = v;
                }
                if (edges & EDGE_TOP) != 0 {
                    self.b.padding_top = v;
                }
                if (edges & EDGE_RIGHT) != 0 {
                    self.b.padding_right = v;
                }
                if (edges & EDGE_BOTTOM) != 0 {
                    self.b.padding_bottom = v;
                }
            }
            Op::Spacing(px) => self.b.spacing = px * z,
            Op::FillWidth => self.b.fill_width = true,
            Op::FillHeight => self.b.fill_height = true,
            Op::Width(px) => {
                self.b.width = px * z;
                self.b.fill_width = false;
            }
            Op::Height(px) => {
                self.b.height = px * z;
                self.b.fill_height = false;
            }
            Op::MinWidth(px) => self.b.min_width = px * z,
            Op::MinHeight(px) => self.b.min_height = px * z,
            Op::MaxWidth(px) => self.b.max_width = px * z,
            Op::MaxHeight(px) => self.b.max_height = px * z,
            Op::Aspect => self.aspect = true,
            Op::OutlineColor(pair) => self.b.outline_color = pick(pair, self.dark),
            Op::OutlineWidth(px) => self.b.outline_width = px * z,
            Op::OutlineOffset(px) => self.outline_offset = Some(px * z),
            Op::Inset => self.inset = true,
            Op::Shadow(None) => {
                self.b.shadow_color = transparent();
                self.b.shadow_blur = 0.0;
                self.b.shadow_offset_y = 0.0;
            }
            Op::Shadow(Some((pair, blur, offset_y))) => {
                self.b.shadow_color = pick(pair, self.dark);
                self.b.shadow_blur = blur * z;
                self.b.shadow_offset_y = offset_y * z;
            }
            Op::Opacity(value) => self.b.opacity = value,
            Op::Visible(visible) => {
                self.b.visible = visible;
                self.t.visible = visible;
            }
            Op::Justify(align) => self.b.alignment = align,
            Op::Items(align) => self.b.cross_alignment = align,
            Op::TextColor(pair) => self.t.color = pick(pair, self.dark),
            Op::FontSize(px) => self.t.font_size = px * z * self.text_scale,
            Op::FontWeight(weight) => self.t.font_weight = weight,
            Op::Tracking(em) => self.tracking = Some(em),
            Op::Leading(multiple) => self.leading = Some(multiple),
            Op::Wrap(wrap) => self.t.wrap = wrap,
            Op::Overflow(overflow) => self.t.overflow = overflow,
            Op::Uppercase(upper) => self.t.uppercase = upper,
            Op::TextAlign(align) => self.t.horizontal_alignment = align,
        }
    }

    fn into_box(self) -> BoxStyle {
        let mut style = self.b;
        style.outline_offset = if self.inset {
            -style.outline_width
        } else {
            self.outline_offset.unwrap_or(0.0)
        };
        if self.aspect {
            if style.width <= 0.0 && style.height > 0.0 {
                style.width = style.height;
            } else if style.height <= 0.0 && style.width > 0.0 {
                style.height = style.width;
            }
        }
        style
    }

    fn into_text(self) -> TextStyle {
        let mut style = self.t;
        if let Some(em) = self.tracking {
            style.letter_spacing = em * style.font_size;
        }
        if let Some(multiple) = self.leading {
            style.line_height = multiple * style.font_size;
        }
        style
    }
}

fn fold(rules: &[Rule], state: &State, env: &Env) -> Acc {
    let bits = state_bits(state);
    let mut acc = Acc::new(env);
    for important in [false, true] {
        for rule in rules
            .iter()
            .filter(|rule| rule.important == important && rule.applies(bits, env))
        {
            for op in &rule.ops {
                acc.apply(*op);
            }
        }
    }
    acc
}

fn state_bits(state: &State) -> u16 {
    let flags = [
        (state.hovered, HOVERED),
        (state.pressed, PRESSED),
        (state.focus_visible, FOCUS_VISIBLE),
        (state.disabled, DISABLED),
        (state.selected, SELECTED),
        (state.open, OPEN),
        (state.checked, CHECKED),
        (state.invalid, INVALID),
        (state.first, FIRST),
        (state.last, LAST),
    ];
    flags
        .iter()
        .filter(|(on, _)| *on)
        .fold(0, |bits, (_, bit)| bits | *bit)
}

fn box_default() -> BoxStyle {
    BoxStyle {
        background: transparent(),
        border_color: transparent(),
        border_width: 0.0,
        radius_top_left: 0.0,
        radius_top_right: 0.0,
        radius_bottom_left: 0.0,
        radius_bottom_right: 0.0,
        padding_left: 0.0,
        padding_top: 0.0,
        padding_right: 0.0,
        padding_bottom: 0.0,
        spacing: 0.0,
        fill_width: false,
        fill_height: false,
        width: 0.0,
        height: 0.0,
        min_width: 0.0,
        min_height: 0.0,
        max_width: 0.0,
        max_height: 0.0,
        outline_color: transparent(),
        outline_width: 0.0,
        outline_offset: 0.0,
        shadow_color: transparent(),
        shadow_blur: 0.0,
        shadow_offset_y: 0.0,
        opacity: 1.0,
        visible: true,
        alignment: Align::Start,
        cross_alignment: Align::Stretch,
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Cache
// ---------------------------------------------------------------------------------------------------------------------

thread_local! {
    static KEY: RefCell<String> = const { RefCell::new(String::new()) };
    static CACHE: RefCell<HashMap<String, Rc<[Rule]>>> = RefCell::new(HashMap::new());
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

/// Builds the cascade for one slot: the theme's base, its variants, its matching compounds, then `extra`.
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
    let palette = selected("color", &chosen, defaults).filter(|name| ramp_of(name).is_some());

    // The default text colour is the text role, so it sits first in the cascade and any class overrides it.
    let ink = role_pair("ink").unwrap_or((transparent(), transparent()));
    let mut rules = vec![Rule {
        req: 0,
        dark: false,
        min_width: 0.0,
        important: false,
        ops: vec![Op::TextColor(ink)],
    }];

    if let Some(theme) = theme {
        debug_assert!(
            theme.slots.iter().any(|name| same_name(name, slot)),
            "theme {} has no slot {slot}",
            theme.name
        );
        let root = theme.slots.first().copied().unwrap_or("root");
        if inherit_root && !same_name(root, slot) {
            push_theme_slot(&mut rules, theme, root, &chosen, defaults, palette);
        }
        push_theme_slot(&mut rules, theme, slot, &chosen, defaults, palette);
    }

    push_classes(&mut rules, extra, palette);
    rules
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
    palette: Option<&str>,
) {
    push_slot_classes(rules, theme.base, slot, palette);
    for (key, values) in theme.variants {
        let Some(value) = selected(key, chosen, defaults) else {
            continue;
        };
        for (candidate, classes) in values.iter() {
            if *candidate == value {
                push_slot_classes(rules, classes, slot, palette);
            }
        }
    }
    for compound in theme.compound {
        let matched = compound.when.iter().all(|(key, allowed)| {
            selected(key, chosen, defaults).is_some_and(|value| allowed.contains(&value))
        });
        if matched {
            push_slot_classes(rules, compound.class, slot, palette);
        }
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

fn push_slot_classes(
    rules: &mut Vec<Rule>,
    entries: &[(&str, &str)],
    slot: &str,
    palette: Option<&str>,
) {
    for (entry_slot, classes) in entries {
        if same_name(entry_slot, slot) {
            push_classes(rules, classes, palette);
        }
    }
}

fn push_classes(rules: &mut Vec<Rule>, classes: &str, palette: Option<&str>) {
    for token in classes.split_whitespace() {
        match parse_class(token, palette) {
            Some(rule) => rules.push(rule),
            None => note_unknown(token),
        }
    }
}

/// Parses one class: its modifiers, its important flag and its utility. `None` if any part is outside the subset.
fn parse_class(token: &str, palette: Option<&str>) -> Option<Rule> {
    let (leading, rest) = match token.strip_prefix('!') {
        Some(rest) => (true, rest),
        None => (false, token),
    };
    let segments = split_top_level(rest);
    let (utility, modifiers) = segments.split_last()?;
    let (utility, trailing) = match utility.strip_suffix('!') {
        Some(rest) => (rest, true),
        None => (*utility, false),
    };
    let mut conds = Conds::default();
    for modifier in modifiers {
        if !apply_modifier(modifier, &mut conds) {
            return None;
        }
    }
    let ops = parse_utility(utility, palette)?;
    Some(Rule {
        req: conds.req,
        dark: conds.dark,
        min_width: conds.min_width,
        important: leading || trailing,
        ops,
    })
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

/// Adds one modifier to the conditions. `false` for a modifier outside the subset, which skips its class.
fn apply_modifier(modifier: &str, conds: &mut Conds) -> bool {
    match modifier {
        "dark" => conds.dark = true,
        "sm" | "md" | "lg" | "xl" => {
            conds.min_width = conds.min_width.max(breakpoint(modifier));
        }
        other => match state_flag(other) {
            Some(bit) => conds.req |= bit,
            None => return false,
        },
    }
    true
}

fn state_flag(modifier: &str) -> Option<u16> {
    match modifier {
        "hover" => Some(HOVERED),
        "active" => Some(PRESSED),
        "focus-visible" | "focus" => Some(FOCUS_VISIBLE),
        "disabled" | "aria-disabled" => Some(DISABLED),
        "aria-selected" | "data-[state=active]" => Some(SELECTED),
        "data-[state=open]" => Some(OPEN),
        "data-[state=checked]" | "aria-checked" => Some(CHECKED),
        "aria-invalid" => Some(INVALID),
        "first" => Some(FIRST),
        "last" => Some(LAST),
        _ => None,
    }
}

fn breakpoint(name: &str) -> f32 {
    match name {
        "sm" => 640.0,
        "md" => 768.0,
        "lg" => 1024.0,
        _ => 1280.0,
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Utilities
// ---------------------------------------------------------------------------------------------------------------------

/// Parses one utility (no modifiers, no `!`). `None` if it is outside the subset.
fn parse_utility(utility: &str, palette: Option<&str>) -> Option<Vec<Op>> {
    if let Some(ops) = keyword_utility(utility) {
        return Some(ops);
    }
    let (family, rest) = utility.split_once('-')?;
    match family {
        "p" => padding(ALL_EDGES, rest),
        "px" => padding(EDGE_LEFT | EDGE_RIGHT, rest),
        "py" => padding(EDGE_TOP | EDGE_BOTTOM, rest),
        "pt" => padding(EDGE_TOP, rest),
        "pr" | "pe" => padding(EDGE_RIGHT, rest),
        "pb" => padding(EDGE_BOTTOM, rest),
        "pl" | "ps" => padding(EDGE_LEFT, rest),
        "gap" | "space" => spacing(rest),
        "w" => width(rest),
        "h" => height(rest),
        "size" => {
            let px = scale(rest)?;
            Some(vec![Op::Width(px), Op::Height(px)])
        }
        "min" => match rest.split_once('-')? {
            ("w", value) => Some(vec![Op::MinWidth(scale(value)?)]),
            ("h", value) => Some(vec![Op::MinHeight(scale(value)?)]),
            _ => None,
        },
        "max" => match rest.split_once('-')? {
            ("w", value) => Some(vec![Op::MaxWidth(max_width(value)?)]),
            ("h", value) => Some(vec![Op::MaxHeight(scale(value)?)]),
            _ => None,
        },
        "rounded" => radius(rest),
        "border" => border(rest, palette),
        "ring" => ring(rest, palette),
        "outline" => outline(rest, palette),
        "shadow" => shadow_ops(rest),
        "opacity" => Some(vec![Op::Opacity(number(rest)? / 100.0)]),
        "bg" => background(rest, palette),
        "text" => text(rest, palette),
        "font" => font_weight(rest).map(|weight| vec![Op::FontWeight(weight)]),
        "leading" => leading(rest).map(|multiple| vec![Op::Leading(multiple)]),
        "tracking" => tracking(rest).map(|em| vec![Op::Tracking(em)]),
        "justify" => justify(rest).map(|align| vec![Op::Justify(align)]),
        "items" => items(rest).map(|align| vec![Op::Items(align)]),
        _ => None,
    }
}

/// Utilities with no value.
fn keyword_utility(utility: &str) -> Option<Vec<Op>> {
    match utility {
        "hidden" | "sr-only" => Some(vec![Op::Visible(false)]),
        "truncate" => Some(vec![Op::Wrap(Wrap::NoWrap), Op::Overflow(Overflow::Elide)]),
        "uppercase" => Some(vec![Op::Uppercase(true)]),
        "border" => Some(vec![Op::BorderWidth(1.0)]),
        "ring" => Some(vec![Op::OutlineWidth(1.0), Op::OutlineOffset(0.0)]),
        "ring-inset" => Some(vec![Op::Inset]),
        "outline" => Some(vec![Op::OutlineWidth(1.0)]),
        "outline-none" => Some(vec![Op::OutlineWidth(0.0)]),
        "shadow" => shadow_ops("sm"),
        "aspect-square" => Some(vec![Op::Aspect]),
        "rounded" => Some(vec![Op::Radius(ALL_CORNERS, 4.0)]),
        _ => None,
    }
}

/// A spacing value on the 4 px scale: `N` is `N * 4` px, `px` is 1 px, and `[...]` is an arbitrary length.
fn scale(value: &str) -> Option<f32> {
    if value == "px" {
        return Some(1.0);
    }
    if value.starts_with('[') {
        return arbitrary_length(value);
    }
    number(value).map(|n| n * 4.0)
}

/// A plain number such as `2`, `0.5` or `75`.
fn number(value: &str) -> Option<f32> {
    if value.is_empty() || !value.bytes().all(|b| b.is_ascii_digit() || b == b'.') {
        return None;
    }
    value.parse().ok()
}

/// `[336px]`, `[2rem]` or `[var(--rl-size-control-md)]`, as raw pixels before the zoom.
fn arbitrary_length(value: &str) -> Option<f32> {
    let inner = value.strip_prefix('[')?.strip_suffix(']')?;
    if let Some(name) = inner.strip_prefix("var(").and_then(|s| s.strip_suffix(')')) {
        return token_length(name);
    }
    if let Some(px) = inner.strip_suffix("px") {
        return number(px);
    }
    if let Some(rem) = inner.strip_suffix("rem") {
        return number(rem).map(|n| n * 16.0);
    }
    None
}

/// The length tokens a utility can name through `var(...)`, in raw pixels (`tokens.slint` before the zoom).
const LENGTH_TOKENS: &[(&str, f32)] = &[
    ("--rl-space-0", 0.0),
    ("--rl-space-1", 4.0),
    ("--rl-space-2", 8.0),
    ("--rl-space-3", 12.0),
    ("--rl-space-4", 16.0),
    ("--rl-space-5", 20.0),
    ("--rl-space-6", 24.0),
    ("--rl-space-8", 32.0),
    ("--rl-space-10", 40.0),
    ("--rl-space-12", 48.0),
    ("--rl-radius-none", 0.0),
    ("--rl-radius-r4", 4.0),
    ("--rl-radius-r6", 6.0),
    ("--rl-radius-r8", 8.0),
    ("--rl-radius-control", 6.0),
    ("--rl-radius-surface", 6.0),
    ("--rl-radius-pill", 9999.0),
    ("--rl-size-control-xs", 22.0),
    ("--rl-size-control-sm", 28.0),
    ("--rl-size-control-md", 34.0),
    ("--rl-size-control-lg", 40.0),
    ("--rl-size-control-xl", 46.0),
    ("--rl-size-badge-height", 18.0),
    ("--rl-size-badge-dot", 8.0),
    ("--rl-size-kbd-height", 20.0),
    ("--rl-size-tag-height", 24.0),
    ("--rl-size-avatar-sm", 24.0),
    ("--rl-size-avatar-md", 32.0),
    ("--rl-size-avatar-lg", 40.0),
    ("--rl-size-presence-dot", 10.0),
    ("--rl-size-progress-height", 6.0),
    ("--rl-size-skeleton-line", 12.0),
    ("--rl-size-sheet-sm", 320.0),
    ("--rl-size-sheet-md", 400.0),
    ("--rl-size-sheet-lg", 560.0),
    ("--rl-size-dialog-sm", 384.0),
    ("--rl-size-dialog-md", 480.0),
    ("--rl-size-dialog-lg", 640.0),
    ("--rl-size-sidebar-width", 240.0),
    ("--rl-size-sidebar-row-height", 36.0),
    ("--rl-size-rail-width", 48.0),
    ("--rl-size-tab-bar-height", 56.0),
    ("--rl-size-tree-row-height", 30.0),
    ("--rl-size-menu-row-height", 28.0),
    ("--rl-icon-small", 16.0),
    ("--rl-icon-medium", 20.0),
    ("--rl-icon-large", 24.0),
];

fn token_length(name: &str) -> Option<f32> {
    LENGTH_TOKENS
        .iter()
        .find(|(token, _)| *token == name)
        .map(|(_, px)| *px)
}

fn padding(edges: u8, rest: &str) -> Option<Vec<Op>> {
    Some(vec![Op::Padding(edges, scale(rest)?)])
}

/// `gap-N`, `gap-x-N`, `gap-y-N`, `space-x-N` and `space-y-N` all set the spacing between children.
fn spacing(rest: &str) -> Option<Vec<Op>> {
    let value = rest
        .strip_prefix("x-")
        .or_else(|| rest.strip_prefix("y-"))
        .unwrap_or(rest);
    Some(vec![Op::Spacing(scale(value)?)])
}

fn width(rest: &str) -> Option<Vec<Op>> {
    if rest == "full" {
        return Some(vec![Op::FillWidth]);
    }
    Some(vec![Op::Width(scale(rest)?)])
}

fn height(rest: &str) -> Option<Vec<Op>> {
    if rest == "full" {
        return Some(vec![Op::FillHeight]);
    }
    Some(vec![Op::Height(scale(rest)?)])
}

/// The Tailwind max-width names (`max-w-md`, rem times 16), else a spacing value.
fn max_width(value: &str) -> Option<f32> {
    let named = match value {
        "xs" => Some(320.0),
        "sm" => Some(384.0),
        "md" => Some(448.0),
        "lg" => Some(512.0),
        "xl" => Some(576.0),
        "2xl" => Some(672.0),
        "3xl" => Some(768.0),
        "4xl" => Some(896.0),
        "5xl" => Some(1024.0),
        "6xl" => Some(1152.0),
        "7xl" => Some(1280.0),
        _ => None,
    };
    named.or_else(|| scale(value))
}

/// `rounded`, `rounded-<size>`, and `rounded-<side>[-<size>]` for the sides and corners.
fn radius(rest: &str) -> Option<Vec<Op>> {
    let (corners, size) = match rest.split_once('-') {
        Some((side, size)) => (side_corners(side)?, size),
        None => match side_corners(rest) {
            Some(corners) => (corners, ""),
            None => (ALL_CORNERS, rest),
        },
    };
    Some(vec![Op::Radius(corners, radius_size(size)?)])
}

fn side_corners(side: &str) -> Option<u8> {
    match side {
        "t" => Some(CORNER_TL | CORNER_TR),
        "b" => Some(CORNER_BL | CORNER_BR),
        "s" | "l" => Some(CORNER_TL | CORNER_BL),
        "e" | "r" => Some(CORNER_TR | CORNER_BR),
        "tl" | "ss" => Some(CORNER_TL),
        "tr" | "se" => Some(CORNER_TR),
        "bl" | "es" => Some(CORNER_BL),
        "br" | "ee" => Some(CORNER_BR),
        _ => None,
    }
}

/// The radius scale in pixels. The empty size is the default `rounded`, the token `radius-r4`. Sizes with a token
/// (`md`, `lg`, `full`) use it; the rest keep the Tailwind values.
fn radius_size(size: &str) -> Option<f32> {
    match size {
        "" | "sm" => Some(4.0),
        "none" => Some(0.0),
        "xs" => Some(2.0),
        "md" => Some(6.0),
        "lg" => Some(8.0),
        "xl" => Some(12.0),
        "2xl" => Some(16.0),
        "3xl" => Some(24.0),
        "full" => Some(9999.0),
        _ => None,
    }
}

fn border(rest: &str, palette: Option<&str>) -> Option<Vec<Op>> {
    if let Some(width) = border_width(rest) {
        return Some(vec![Op::BorderWidth(width)]);
    }
    Some(vec![Op::BorderColor(color_pair(rest, "border", palette)?)])
}

/// `border-N` and `border-x-N` style widths. The sides `x`, `y`, `t`, `b`, `l`, `r`, `s` and `e` all set the border on
/// every side (the spike's stated limit; per-side borders are not in the slint struct yet).
fn border_width(rest: &str) -> Option<f32> {
    if is_side(rest) {
        return Some(1.0);
    }
    match rest.split_once('-') {
        Some((side, width)) if is_side(side) => number(width),
        _ => number(rest),
    }
}

fn is_side(value: &str) -> bool {
    matches!(value, "x" | "y" | "t" | "b" | "l" | "r" | "s" | "e")
}

fn ring(rest: &str, palette: Option<&str>) -> Option<Vec<Op>> {
    outline_like(rest, "ring", palette, Op::OutlineWidth, Op::OutlineOffset)
}

fn outline(rest: &str, palette: Option<&str>) -> Option<Vec<Op>> {
    outline_like(
        rest,
        "outline",
        palette,
        Op::OutlineWidth,
        Op::OutlineOffset,
    )
}

/// `ring` and `outline` share one shape: `-N` is the width, `-offset-N` the offset, `-<colour>` the colour.
fn outline_like(
    rest: &str,
    slot: &str,
    palette: Option<&str>,
    width: fn(f32) -> Op,
    offset: fn(f32) -> Op,
) -> Option<Vec<Op>> {
    if let Some(value) = rest.strip_prefix("offset-") {
        return Some(vec![offset(number(value)?)]);
    }
    if let Some(value) = number(rest) {
        return Some(vec![width(value)]);
    }
    Some(vec![Op::OutlineColor(color_pair(rest, slot, palette)?)])
}

fn shadow_ops(size: &str) -> Option<Vec<Op>> {
    match size {
        "none" => Some(vec![Op::Shadow(None)]),
        "xs" => Some(drop_shadow(1.0, 2.0, 5)),
        "sm" => Some(drop_shadow(1.0, 3.0, 10)),
        "md" => Some(drop_shadow(4.0, 6.0, 10)),
        "lg" => Some(drop_shadow(10.0, 15.0, 10)),
        "xl" => Some(drop_shadow(20.0, 25.0, 10)),
        "2xl" => Some(drop_shadow(25.0, 50.0, 25)),
        _ => None,
    }
}

/// A black drop shadow of the given offset, blur and opacity percentage (the dominant layer of the Tailwind shadow).
fn drop_shadow(offset_y: f32, blur: f32, percent: u32) -> Vec<Op> {
    vec![Op::Shadow(Some((black_pair(percent), blur, offset_y)))]
}

fn background(rest: &str, palette: Option<&str>) -> Option<Vec<Op>> {
    // The web's `bg-inverted` shortcut also sets the text to neutral-50.
    if rest == "inverted" {
        return Some(vec![
            Op::Background(ramp_pair("neutral", 950)?),
            Op::TextColor(ramp_pair("neutral", 50)?),
        ]);
    }
    Some(vec![Op::Background(color_pair(rest, "bg", palette)?)])
}

fn text(rest: &str, palette: Option<&str>) -> Option<Vec<Op>> {
    if let Some(px) = text_size(rest) {
        return Some(vec![Op::FontSize(px)]);
    }
    if let Some(align) = text_align(rest) {
        return Some(vec![Op::TextAlign(align)]);
    }
    Some(vec![Op::TextColor(color_pair(rest, "text", palette)?)])
}

/// The font sizes in pixels. `xs`, `sm` and `base` are the type tokens (caption, body, subheading) at the same size; the
/// rest have no token and keep the Tailwind values.
fn text_size(name: &str) -> Option<f32> {
    match name {
        "xs" => Some(12.0),
        "sm" => Some(14.0),
        "base" => Some(16.0),
        "lg" => Some(18.0),
        "xl" => Some(20.0),
        "2xl" => Some(24.0),
        "3xl" => Some(30.0),
        _ => None,
    }
}

fn text_align(name: &str) -> Option<TextAlign> {
    match name {
        "left" | "start" => Some(TextAlign::Left),
        "center" => Some(TextAlign::Center),
        "right" | "end" => Some(TextAlign::Right),
        _ => None,
    }
}

fn font_weight(name: &str) -> Option<i32> {
    match name {
        "normal" => Some(400),
        "medium" => Some(500),
        "semibold" => Some(600),
        "bold" => Some(700),
        _ => None,
    }
}

fn leading(name: &str) -> Option<f32> {
    match name {
        "none" => Some(1.0),
        "tight" => Some(1.25),
        "snug" => Some(1.375),
        "normal" => Some(1.5),
        "relaxed" => Some(1.625),
        "loose" => Some(2.0),
        _ => None,
    }
}

fn tracking(name: &str) -> Option<f32> {
    match name {
        "tighter" => Some(-0.05),
        "tight" => Some(-0.025),
        "normal" => Some(0.0),
        "wide" => Some(0.025),
        "wider" => Some(0.05),
        "widest" => Some(0.1),
        _ => None,
    }
}

fn justify(name: &str) -> Option<Align> {
    match name {
        "start" => Some(Align::Start),
        "center" => Some(Align::Center),
        "end" => Some(Align::End),
        "between" => Some(Align::SpaceBetween),
        "around" => Some(Align::SpaceAround),
        "evenly" => Some(Align::SpaceEvenly),
        _ => None,
    }
}

fn items(name: &str) -> Option<Align> {
    match name {
        "start" => Some(Align::Start),
        "center" => Some(Align::Center),
        "end" => Some(Align::End),
        "stretch" => Some(Align::Stretch),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Colours
// ---------------------------------------------------------------------------------------------------------------------

/// The intent names the web preset maps to roles (`INTENT_ROLES`) or, for three of them, to neutral shades (`INTENTS`).
/// The four entries are the text, bg, border and ring slot in that order.
#[derive(Clone, Copy)]
enum Intent {
    Role(&'static str),
    Shade(u16),
}

const INTENTS: &[(&str, [Intent; 4])] = &[
    (
        "default",
        [
            Intent::Role("ink"),
            Intent::Role("surface-base"),
            Intent::Role("border-subtle"),
            Intent::Role("focus"),
        ],
    ),
    (
        "muted",
        [
            Intent::Role("muted"),
            Intent::Role("surface-hover"),
            Intent::Role("border-subtle"),
            Intent::Role("focus"),
        ],
    ),
    (
        "elevated",
        [
            Intent::Role("ink"),
            Intent::Role("surface-raised"),
            Intent::Role("border-subtle"),
            Intent::Role("focus"),
        ],
    ),
    (
        "accented",
        [
            Intent::Role("ink"),
            Intent::Role("surface-pressed"),
            Intent::Role("border-strong"),
            Intent::Role("focus"),
        ],
    ),
    (
        "dimmed",
        [
            Intent::Role("faint"),
            Intent::Role("surface-sunken"),
            Intent::Role("border-subtle"),
            Intent::Role("focus"),
        ],
    ),
    (
        "toned",
        [
            Intent::Shade(800),
            Intent::Shade(200),
            Intent::Shade(300),
            Intent::Shade(600),
        ],
    ),
    (
        "highlighted",
        [
            Intent::Shade(950),
            Intent::Shade(200),
            Intent::Shade(800),
            Intent::Shade(950),
        ],
    ),
    (
        "inverted",
        [
            Intent::Shade(50),
            Intent::Shade(950),
            Intent::Shade(800),
            Intent::Shade(700),
        ],
    ),
];

/// The colour of a `bg-`, `text-`, `border-`, `ring-` or `outline-` value (`name` is the text after the slot), with an
/// optional `/NN` alpha. `palette` is the `color` variant, which feeds the `var(--rl-bg)` family.
fn color_pair(name: &str, slot: &str, palette: Option<&str>) -> Option<Pair> {
    let (base, percent) = split_alpha(name)?;
    let pair = color_of(base, slot, palette)?;
    Some((scale_alpha(pair.0, percent), scale_alpha(pair.1, percent)))
}

/// Splits `primary/10` into `("primary", 10)`. A value with no alpha is 100 percent.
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

fn color_of(base: &str, slot: &str, palette: Option<&str>) -> Option<Pair> {
    if let Some(inner) = base.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        let var = inner
            .strip_prefix("var(")
            .and_then(|s| s.strip_suffix(')'))?;
        return var_pair(var, palette);
    }
    if let Some(pair) = intent_pair(base, slot) {
        return Some(pair);
    }
    theme_color(base)
        .or_else(|| palette_pair(base))
        .or_else(|| role_pair(base))
}

/// The intent names of the web preset. `None` when the name is not an intent or the slot has no intent.
fn intent_pair(name: &str, slot: &str) -> Option<Pair> {
    let index = match slot {
        "text" => 0,
        "bg" => 1,
        "border" => 2,
        "ring" => 3,
        _ => return None,
    };
    let (_, intents) = INTENTS.iter().find(|(intent, _)| *intent == name)?;
    match intents[index] {
        Intent::Role(key) => role_pair(key),
        Intent::Shade(shade) => ramp_pair("neutral", shade),
    }
}

fn theme_color(name: &str) -> Option<Pair> {
    match name {
        "transparent" => Some((transparent(), transparent())),
        "white" | "on-scrim" => Some(fixed(255, 255, 255)),
        "black" | "scrim" => Some(fixed(0, 0, 0)),
        "current" => role_pair("ink"),
        _ => None,
    }
}

/// The `var(--rl-...)` colours the web's `rl-color-*` rule sets, and the palette and role variables.
fn var_pair(var: &str, palette: Option<&str>) -> Option<Pair> {
    match var {
        "--rl-bg" | "--rl-ring" | "--rl-border" => Some(palette_var(palette, 500)),
        "--rl-bg-hover" | "--rl-text" => Some(palette_var(palette, 600)),
        _ => var
            .strip_prefix("--rl-")
            .and_then(|rest| palette_pair(rest).or_else(|| role_var_pair(var))),
    }
}

/// The palette a `var(--rl-bg)` family colour reads. An unset palette is transparent, as an undefined CSS variable is.
fn palette_var(palette: Option<&str>, shade: u16) -> Pair {
    palette
        .and_then(|name| ramp_pair(name, shade))
        .unwrap_or((transparent(), transparent()))
}

/// A palette name (its DEFAULT shade 500) or a palette and shade (`primary-600`).
fn palette_pair(base: &str) -> Option<Pair> {
    if ramp_of(base).is_some() {
        return ramp_pair(base, 500);
    }
    let (name, shade) = base.rsplit_once('-')?;
    ramp_pair(name, shade.parse().ok()?)
}

fn ramp_pair(name: &str, shade: u16) -> Option<Pair> {
    let ramp = ramp_of(name)?;
    let (light, dark) = ramp[shade_index(shade)?];
    Some((rgba(light), rgba(dark)))
}

fn ramp_of(name: &str) -> Option<&'static Ramp> {
    RAMPS
        .iter()
        .find(|(palette, _)| *palette == name)
        .map(|(_, ramp)| ramp)
}

/// The index of a web shade in a ramp: 50 to 950, with 500 the DEFAULT. Shades 0 and 1000 are not web shades.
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

/// A role by its web key (`surface-raised`, `ink`, `border-subtle`).
fn role_pair(key: &str) -> Option<Pair> {
    ROLES
        .iter()
        .find(|(path, _, _)| role_key(path).as_deref() == Some(key))
        .map(|(_, light, dark)| (rgba(*light), rgba(*dark)))
}

/// A role by its CSS variable (`--rl-color-surface-raised`).
fn role_var_pair(var: &str) -> Option<Pair> {
    ROLES
        .iter()
        .find(|(path, _, _)| format!("--rl-{}", path.replace('.', "-")) == var)
        .map(|(_, light, dark)| (rgba(*light), rgba(*dark)))
}

/// The web key of a role token path, as `ROLE_PATH` and `roleKeyFor` in `preset.ts` derive it.
fn role_key(path: &str) -> Option<String> {
    let rest = path.strip_prefix("color.")?;
    let (group, tail) = rest.split_once('.')?;
    match group {
        "text" if tail == "primary" => Some("ink".to_owned()),
        "text" => Some(tail.to_owned()),
        "accent" if tail == "default" => Some("accent".to_owned()),
        "focus" => Some("focus".to_owned()),
        "surface" | "border" | "accent" | "status" | "disabled" => Some(format!("{group}-{tail}")),
        _ => None,
    }
}

fn rgba(color: Rgba) -> Color {
    Color::from_argb_u8(color.a, color.r, color.g, color.b)
}

fn fixed(red: u8, green: u8, blue: u8) -> Pair {
    let color = Color::from_rgb_u8(red, green, blue);
    (color, color)
}

fn transparent() -> Color {
    Color::from_argb_u8(0, 0, 0, 0)
}

fn black_pair(percent: u32) -> Pair {
    let color = Color::from_argb_u8(alpha_byte(255, percent), 0, 0, 0);
    (color, color)
}

fn scale_alpha(color: Color, percent: u32) -> Color {
    Color::from_argb_u8(
        alpha_byte(color.alpha(), percent),
        color.red(),
        color.green(),
        color.blue(),
    )
}

/// `alpha` times `percent` of 100, rounded.
fn alpha_byte(alpha: u8, percent: u32) -> u8 {
    ((u32::from(alpha) * percent + 50) / 100) as u8
}

fn pick(pair: Pair, dark: bool) -> Color {
    if dark { pair.1 } else { pair.0 }
}

// ---------------------------------------------------------------------------------------------------------------------
// Debug logging of unknown utilities
// ---------------------------------------------------------------------------------------------------------------------

/// In debug builds, logs a utility the resolver skipped, once per process.
#[cfg(debug_assertions)]
fn note_unknown(token: &str) {
    use std::collections::HashSet;
    use std::sync::{Mutex, OnceLock};

    static SEEN: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    let seen = SEEN.get_or_init(|| Mutex::new(HashSet::new()));
    let Ok(mut set) = seen.lock() else {
        return;
    };
    if set.insert(token.to_owned()) {
        eprintln!("rimelight ui: skipped utility `{token}` (outside the shared subset)");
    }
}

#[cfg(not(debug_assertions))]
fn note_unknown(_token: &str) {}

#[cfg(test)]
mod tests {
    use super::*;

    fn idle() -> State {
        State::default()
    }

    fn light() -> Env {
        Env::default()
    }

    #[test]
    fn p_4_is_sixteen_pixels_on_every_side() {
        let style = resolve_box("", "root", "", "p-4", &idle(), &light());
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
        let day = resolve_box("", "root", "", "bg-elevated", &idle(), &light());
        let night = resolve_box(
            "",
            "root",
            "",
            "bg-elevated",
            &idle(),
            &Env {
                dark: true,
                ..light()
            },
        );
        assert_ne!(day.background, night.background);
        let (role_light, role_dark) = role_pair("surface-raised").expect("the surface-raised role");
        assert_eq!(day.background, role_light);
        assert_eq!(night.background, role_dark);
    }

    #[test]
    fn hover_applies_only_while_hovered() {
        let hovered = State {
            hovered: true,
            ..idle()
        };
        let resting = resolve_box("", "root", "", "hover:bg-primary-600", &idle(), &light());
        let over = resolve_box("", "root", "", "hover:bg-primary-600", &hovered, &light());
        assert_eq!(resting.background, transparent());
        assert_eq!(over.background, Color::from_rgb_u8(22, 89, 196));
    }

    #[test]
    fn a_later_class_wins() {
        let style = resolve_box("", "root", "", "p-2 p-4", &idle(), &light());
        assert_eq!(style.padding_left, 16.0);
    }

    #[test]
    fn important_beats_a_later_class() {
        let style = resolve_box("", "root", "", "!p-0 p-4", &idle(), &light());
        assert_eq!(style.padding_left, 0.0);
    }

    #[test]
    fn colour_alpha_is_a_percentage() {
        let style = resolve_box("", "root", "", "bg-primary/10", &idle(), &light());
        assert_eq!(style.background.alpha(), 26);
        assert_eq!(style.background.red(), 13);
    }

    #[test]
    fn rounded_t_none_keeps_the_bottom_radii() {
        let style = resolve_box("", "root", "", "rounded rounded-t-none", &idle(), &light());
        assert_eq!(style.radius_top_left, 0.0);
        assert_eq!(style.radius_top_right, 0.0);
        assert_eq!(style.radius_bottom_left, 4.0);
        assert_eq!(style.radius_bottom_right, 4.0);
    }

    #[test]
    fn button_root_uses_the_control_token_and_primary() {
        let variants = "variant=solid color=primary size=md";
        let idle_style = resolve_box("button", "root", variants, "", &idle(), &light());
        assert_eq!(idle_style.height, 34.0);
        assert_eq!(idle_style.background, Color::from_rgb_u8(13, 127, 255));
        let hovered = State {
            hovered: true,
            ..idle()
        };
        let over = resolve_box("button", "root", variants, "", &hovered, &light());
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
            &light(),
        );
        assert_eq!(style.radius_top_left, 9999.0);
        assert_eq!(style.radius_bottom_right, 9999.0);
    }

    #[test]
    fn card_outline_root_has_its_ring() {
        let style = resolve_box("card", "root", "variant=outline", "", &idle(), &light());
        assert_eq!(style.outline_width, 1.0);
        let (focus, _) = role_pair("focus").expect("the focus role");
        assert_eq!(style.outline_color, focus);
    }

    #[test]
    fn kebab_slot_and_key_names_match_the_web_spelling() {
        assert!(same_name("leading-icon", "leadingIcon"));
        assert!(same_name("field-group", "fieldGroup"));
        assert!(!same_name("label", "leadingIcon"));
        let env = Env::default();
        let state = State::default();
        let kebab = resolve_text("button", "leading-icon", "", "", &state, &env);
        let camel = resolve_text("button", "leadingIcon", "", "", &state, &env);
        assert_eq!(kebab, camel);
    }

    #[test]
    fn a_slot_inherits_the_root_text_colour() {
        let env = Env::default();
        let state = State::default();
        let root = resolve_text(
            "button",
            "root",
            "variant=solid color=primary",
            "",
            &state,
            &env,
        );
        let label = resolve_text(
            "button",
            "label",
            "variant=solid color=primary",
            "",
            &state,
            &env,
        );
        assert_eq!(label.color, root.color);
        let ink = resolve_text("", "", "", "", &state, &env);
        assert_ne!(label.color, ink.color);
    }

    #[test]
    fn zoom_doubles_padding() {
        let zoomed = Env {
            zoom: 2.0,
            ..light()
        };
        let style = resolve_box("", "root", "", "p-4", &idle(), &zoomed);
        assert_eq!(style.padding_left, 32.0);
    }

    #[test]
    #[ignore = "benchmark: run with --ignored --nocapture"]
    fn bench_500_buttons() {
        let env = light();
        let variants = "variant=solid color=primary size=md";
        let start = std::time::Instant::now();
        let cold = resolve_box("button", "root", variants, "", &idle(), &env);
        let cold_time = start.elapsed();
        std::hint::black_box(cold);

        let start = std::time::Instant::now();
        for index in 0..500 {
            let state = State {
                hovered: index % 2 == 0,
                pressed: index % 3 == 0,
                disabled: index % 5 == 0,
                ..idle()
            };
            std::hint::black_box(resolve_box("button", "root", variants, "", &state, &env));
        }
        let warm = start.elapsed();
        println!("cold first call: {} ns", cold_time.as_nanos());
        println!("warm, 500 calls: {} ns per call", warm.as_nanos() / 500);
    }
}
