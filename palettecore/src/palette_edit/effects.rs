//! The extra palettes of a PLAYPAL, which the game switches to for screen
//! effects such as pain, item pickups and the radiation suit.
//!
//! A layout (Doom or Hexen) fixes which effects there are and how many
//! palettes each has. Every effect mixes each color towards a target: its
//! first palette with the first target and amount, its last palette with
//! the last ones, and the palettes between along a curve. Either end may
//! instead be derived from the other, on the gradient that starts at the
//! normal palette (amount 0) before the first palette. The built-in
//! settings reproduce the games' own palettes exactly from their normal
//! palette; settings in the file override them, for the whole palette or
//! per range.

use std::collections::BTreeMap;

use indexmap::IndexMap;
use palette::{IntoColor, LinSrgb, Oklcha, Srgb, convert::FromColorUnclamped};
use serde::{Deserialize, Serialize};

use crate::color::ConvertibleColor;
use crate::color_palette::RangeDefinition;

use super::get_fitted;

/// Which palettes a PLAYPAL holds, after the normal one
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PlaypalLayout {
    /// 14 palettes, used by Doom, Heretic and Strife
    Doom,
    /// 28 palettes
    Hexen,
}

/// A screen effect of the game, shown with one or more palettes
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Effect {
    /// Pain, more red the more damage was taken; also Doom's berserk pack
    Damage,
    /// Picking up an item
    Pickup,
    /// Wearing Doom's radiation suit
    Radiation,
    /// Hexen: being poisoned
    Poison,
    /// Hexen: being frozen
    Ice,
    /// Hexen: the Cleric firing the Wraithverge
    Wraithverge,
    /// Hexen: the Mage firing the Bloodscourge
    Bloodscourge,
}

/// An effect's place in a PLAYPAL: `count` palettes from `first`, of
/// which the first `unused` never show in the games
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EffectGroup {
    pub effect: Effect,
    pub first: usize,
    pub count: usize,
    /// Every game picks the palette of a counter as `first + min((count +
    /// 7) / 8, last)`, which is never the first
    pub unused: usize,
}

const fn group(effect: Effect, first: usize, count: usize) -> EffectGroup {
    EffectGroup { effect, first, count, unused: 0 }
}

const fn counted(effect: Effect, first: usize, count: usize) -> EffectGroup {
    EffectGroup { effect, first, count, unused: 1 }
}

const DOOM_GROUPS: [EffectGroup; 3] = [
    counted(Effect::Damage, 1, 8),
    counted(Effect::Pickup, 9, 4),
    group(Effect::Radiation, 13, 1),
];

const HEXEN_GROUPS: [EffectGroup; 6] = [
    counted(Effect::Damage, 1, 8),
    counted(Effect::Pickup, 9, 4),
    counted(Effect::Poison, 13, 8),
    group(Effect::Ice, 21, 1),
    group(Effect::Wraithverge, 22, 3),
    group(Effect::Bloodscourge, 25, 3),
];

impl PlaypalLayout {
    pub const ALL: [PlaypalLayout; 2] = [PlaypalLayout::Doom, PlaypalLayout::Hexen];

    pub fn get_name(self) -> &'static str {
        match self {
            PlaypalLayout::Doom => "Doom, Heretic, Strife",
            PlaypalLayout::Hexen => "Hexen",
        }
    }

    pub fn get_groups(self) -> &'static [EffectGroup] {
        match self {
            PlaypalLayout::Doom => &DOOM_GROUPS,
            PlaypalLayout::Hexen => &HEXEN_GROUPS,
        }
    }

    /// Palettes in the PLAYPAL, the normal one included
    pub fn get_palette_count(self) -> usize {
        self.get_groups().iter().map(|group| group.first + group.count).max().unwrap_or(1)
    }

    pub fn get_group(self, effect: Effect) -> Option<EffectGroup> {
        self.get_groups().iter().copied().find(|group| group.effect == effect)
    }

    /// The effect a palette belongs to and its position among the
    /// effect's palettes; None for the normal palette
    pub fn get_palette_effect(self, palette: usize) -> Option<(EffectGroup, usize)> {
        self.get_groups()
            .iter()
            .find(|group| (group.first..group.first + group.count).contains(&palette))
            .map(|group| (*group, palette - group.first))
    }
}

impl Effect {
    pub fn get_name(self) -> &'static str {
        match self {
            Effect::Damage => "Damage",
            Effect::Pickup => "Pickup",
            Effect::Radiation => "Radiation",
            Effect::Poison => "Poison",
            Effect::Ice => "Ice",
            Effect::Wraithverge => "Wraithverge",
            Effect::Bloodscourge => "Bloodscourge",
        }
    }

    /// The operations that reproduce the game's own palettes: a single mix
    pub fn get_built_in(self) -> Vec<EffectOperation> {
        let mix = |color: [u8; 3], amount: f32| End::Mix { color, amount };
        let (first, last) = match self {
            // The game's palettes go evenly from the normal palette to the
            // last: 1/9 to 8/9 of red, 1/8 to 4/8 of gold, 1/10 to 8/10
            Effect::Damage => (End::Derived, mix([255, 0, 0], 8f32 / 9f32)),
            Effect::Pickup => (End::Derived, mix([215, 186, 69], 0.5)),
            // The game's palette was made with a green of 256, one more than
            // a color can hold, so 40 of its values are one higher than these
            Effect::Radiation => (mix([0, 255, 0], 0.125), End::Derived),
            Effect::Poison => (End::Derived, mix([44, 92, 36], 0.8)),
            Effect::Ice => (mix([0, 0, 224], 0.5), End::Derived),
            Effect::Wraithverge => (mix([130, 130, 130], 0.5), mix([70, 70, 70], 0.5)),
            Effect::Bloodscourge => (mix([150, 110, 0], 0.5), mix([100, 73, 0], 0.5)),
        };
        vec![EffectOperation {
            first,
            last,
            curve: EffectCurve::Linear,
            interpolation: Interpolation::Srgb,
        }]
    }
}

/// What an operation of an effect does to a color
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OperationKind {
    /// Towards a target color, along the interpolation
    Mix,
    /// Turns the Oklch hue
    Hue,
    /// Turns the Oklch hue towards a target hue
    HueMix,
    /// Multiplies and adds to perceived lightness
    Lightness,
    /// Multiplies the Oklch chroma
    Chroma,
    /// Multiplies each channel by a filter color in linear light, as seen
    /// through tinted glass
    Multiply,
}

impl OperationKind {
    pub const ALL: [OperationKind; 6] = [
        OperationKind::Mix,
        OperationKind::Hue,
        OperationKind::HueMix,
        OperationKind::Lightness,
        OperationKind::Chroma,
        OperationKind::Multiply,
    ];

    pub fn get_name(self) -> &'static str {
        match self {
            OperationKind::Mix => "Mix",
            OperationKind::Hue => "Hue",
            OperationKind::HueMix => "Hue mix",
            OperationKind::Lightness => "Lightness",
            OperationKind::Chroma => "Chroma",
            OperationKind::Multiply => "Multiply",
        }
    }

    /// Whether the operation blends towards a color, so that the
    /// interpolation matters
    pub fn is_blended(self) -> bool {
        matches!(self, OperationKind::Mix | OperationKind::Multiply)
    }
}

/// An operation's first or last palette: its setting and the amount of it,
/// from 0 (the color unchanged) to 1 (the operation in full), or derived
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum End {
    /// On the gradient between the normal palette, before the first
    /// palette, and the other end: a derived first palette lies 1/count of
    /// the way to the last, a derived last one continues the line from the
    /// normal palette through the first
    Derived,
    Mix { color: [u8; 3], amount: f32 },
    /// Turns the hue by `degrees`
    Hue { degrees: f32, amount: f32 },
    /// Turns the Oklch hue towards `hue`, in degrees, the way the
    /// operation's hue path says; lightness and chroma stay, so grays
    /// stay gray
    HueMix { hue: f32, amount: f32 },
    /// Multiplies perceived lightness by `scale`, then adds `add`, on its
    /// scale of 0 to 100. Where the result falls outside sRGB, chroma and
    /// hue are kept and the lightness stops at the nearest that fits.
    Lightness {
        #[serde(default = "get_unit_scale")]
        scale: f32,
        add: f32,
        amount: f32,
    },
    /// Multiplies chroma by `scale`
    Chroma { scale: f32, amount: f32 },
    Multiply { color: [u8; 3], amount: f32 },
}

impl End {
    /// A set end of the operation, at full amount and a setting that shows
    pub fn create(kind: OperationKind) -> End {
        match kind {
            OperationKind::Mix => End::Mix { color: [255, 255, 255], amount: 0.5 },
            OperationKind::Hue => End::Hue { degrees: 30f32, amount: 1f32 },
            OperationKind::HueMix => End::HueMix { hue: 30f32, amount: 1f32 },
            OperationKind::Lightness => End::Lightness { scale: 1f32, add: 10f32, amount: 1f32 },
            OperationKind::Chroma => End::Chroma { scale: 0.5, amount: 1f32 },
            OperationKind::Multiply => End::Multiply { color: [255, 160, 160], amount: 1f32 },
        }
    }

    pub fn get_kind(self) -> Option<OperationKind> {
        match self {
            End::Derived => None,
            End::Mix { .. } => Some(OperationKind::Mix),
            End::Hue { .. } => Some(OperationKind::Hue),
            End::HueMix { .. } => Some(OperationKind::HueMix),
            End::Lightness { .. } => Some(OperationKind::Lightness),
            End::Chroma { .. } => Some(OperationKind::Chroma),
            End::Multiply { .. } => Some(OperationKind::Multiply),
        }
    }

    pub fn get_amount(self) -> Option<f32> {
        match self {
            End::Derived => None,
            End::Mix { amount, .. }
            | End::Hue { amount, .. }
            | End::HueMix { amount, .. }
            | End::Lightness { amount, .. }
            | End::Chroma { amount, .. }
            | End::Multiply { amount, .. } => Some(amount),
        }
    }

    /// The end with another amount; a derived end stays derived
    pub fn set_amount(mut self, value: f32) -> End {
        match &mut self {
            End::Derived => (),
            End::Mix { amount, .. }
            | End::Hue { amount, .. }
            | End::HueMix { amount, .. }
            | End::Lightness { amount, .. }
            | End::Chroma { amount, .. }
            | End::Multiply { amount, .. } => *amount = value,
        }
        self
    }

    /// The end as another operation, keeping its amount and, between the
    /// two operations with a color, its color
    pub fn convert(self, kind: OperationKind) -> End {
        if self == End::Derived || self.get_kind() == Some(kind) {
            return self;
        }
        let converted = match (self, End::create(kind)) {
            (End::Mix { color, .. } | End::Multiply { color, .. }, End::Mix { amount, .. }) => End::Mix { color, amount },
            (End::Mix { color, .. } | End::Multiply { color, .. }, End::Multiply { amount, .. }) => {
                End::Multiply { color, amount }
            }
            // A color gives its hue
            (End::Mix { color, .. } | End::Multiply { color, .. }, End::HueMix { amount, .. }) => {
                let lch: Oklcha = get_color(color).inner.into_color();
                End::HueMix { hue: lch.hue.into_positive_degrees(), amount }
            }
            (_, created) => created,
        };
        converted.set_amount(self.get_amount().unwrap_or(1f32))
    }

    /// The end `along` of the way from `self` to `other`, both set and of
    /// the same operation; None otherwise
    fn interpolate(self, other: End, along: f32, interpolation: Interpolation) -> Option<End> {
        let between = |from: f32, to: f32| from + (to - from) * along;
        let color = |from: [u8; 3], to: [u8; 3]| mix(from, to, along, interpolation, Rounding::Nearest);
        let amount = between(self.get_amount()?, other.get_amount()?);
        let interpolated = match (self, other) {
            (End::Mix { color: from, .. }, End::Mix { color: to, .. }) => End::Mix { color: color(from, to), amount },
            (End::Hue { degrees: from, .. }, End::Hue { degrees: to, .. }) => End::Hue {
                degrees: between(from, to),
                amount,
            },
            (End::HueMix { hue: from, .. }, End::HueMix { hue: to, .. }) => End::HueMix {
                hue: (from + get_hue_change(from, to, interpolation.get_hue_path()) * along).rem_euclid(360f32),
                amount,
            },
            (
                End::Lightness { scale: from_scale, add: from, .. },
                End::Lightness { scale: to_scale, add: to, .. },
            ) => End::Lightness {
                scale: between(from_scale, to_scale),
                add: between(from, to),
                amount,
            },
            (End::Chroma { scale: from, .. }, End::Chroma { scale: to, .. }) => End::Chroma {
                scale: between(from, to),
                amount,
            },
            (End::Multiply { color: from, .. }, End::Multiply { color: to, .. }) => End::Multiply {
                color: color(from, to),
                amount,
            },
            _ => return None,
        };
        Some(interpolated)
    }

    /// The color after this end's operation, which must be set
    fn apply(self, color: [u8; 3], interpolation: Interpolation) -> [u8; 3] {
        let amount = self.get_amount().unwrap_or(0f32).clamp(0f32, 1f32);
        if amount == 0f32 {
            return color;
        }
        let change_lch = |change: &dyn Fn(&mut Oklcha)| {
            let mut lch: Oklcha = get_color(color).inner.into_color();
            change(&mut lch);
            get_rgb8(get_fitted(&get_color(color), lch, false))
        };
        match self {
            End::Derived => color,
            End::Mix { color: target, .. } => mix(color, target, amount, interpolation, Rounding::TowardsZero),
            End::Multiply { color: filter, .. } => {
                let linear = |rgb: [u8; 3]| Srgb::new(rgb[0], rgb[1], rgb[2]).into_format::<f32>().into_linear();
                let (own, filter) = (linear(color), linear(filter));
                let filtered: Srgb<u8> =
                    Srgb::from_linear(LinSrgb::new(own.red * filter.red, own.green * filter.green, own.blue * filter.blue));
                let target = [filtered.red, filtered.green, filtered.blue];
                mix(color, target, amount, interpolation, Rounding::TowardsZero)
            }
            End::Hue { degrees, .. } => change_lch(&|lch: &mut Oklcha| lch.hue += degrees * amount),
            End::HueMix { hue, .. } => change_lch(&|lch: &mut Oklcha| {
                let own = lch.hue.into_positive_degrees();
                lch.hue = (own + get_hue_change(own, hue, interpolation.get_hue_path()) * amount).into();
            }),
            End::Chroma { scale, .. } => {
                change_lch(&|lch: &mut Oklcha| lch.chroma *= (1f32 + (scale - 1f32) * amount).max(0f32))
            }
            End::Lightness { scale, add, .. } => {
                let mut changed = get_color(color);
                let scaled = changed.get_perceived_lightness() * (1f32 + (scale - 1f32) * amount).max(0f32);
                changed.set_perceived_lightness_keeping_chroma(scaled + add * amount);
                get_rgb8(changed)
            }
        }
    }
}

/// How the palettes between an effect's first and last are spread
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum EffectCurve {
    /// Evenly
    #[default]
    Linear,
    /// The position from first to last raised to `exponent`: below 1 the
    /// effect builds up quickly at first, above 1 slowly
    Gamma { exponent: f32 },
}

impl EffectCurve {
    /// How far from the first settings to the last at `position`, both
    /// from 0 to 1
    pub fn get_amount(self, position: f32) -> f32 {
        match self {
            EffectCurve::Linear => position,
            EffectCurve::Gamma { exponent } => position.powf(exponent),
        }
    }
}

/// Which way the hue turns between two colors
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HuePath {
    /// The shorter way round the hue circle
    Shorter,
    /// The longer way round
    Longer,
    /// Towards higher hue angles
    Increasing,
    /// Towards lower hue angles
    Decreasing,
}

/// The path a color takes towards its target
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub enum Interpolation {
    /// A straight mix of the 8-bit values, as the games' palettes were
    /// made: the change is truncated towards zero
    #[default]
    Srgb,
    /// A straight line in Oklab; colors of opposite hues pass through gray
    Oklab,
    /// Lightness and chroma move evenly while the hue turns the way asked,
    /// keeping colors saturated on the way
    Oklch { hue: HuePath },
}

impl Interpolation {
    /// The way hues turn: the Oklch interpolation's, the shorter way
    /// otherwise
    pub fn get_hue_path(self) -> HuePath {
        match self {
            Interpolation::Oklch { hue } => hue,
            Interpolation::Srgb | Interpolation::Oklab => HuePath::Shorter,
        }
    }
}

/// The lightness scale of files written before it existed, which leaves
/// lightness as it is
fn get_unit_scale() -> f32 {
    1f32
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// One operation of an effect's stack: its first and last palettes, the
/// curve between them and, for operations towards a color, the path
/// colors take
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectOperation {
    /// Effects with one palette use only this, unless it is derived
    pub first: End,
    pub last: End,
    #[serde(default, skip_serializing_if = "is_default")]
    pub curve: EffectCurve,
    #[serde(default, skip_serializing_if = "is_default")]
    pub interpolation: Interpolation,
}

impl EffectOperation {
    /// A new operation: its last palette set, the others derived
    pub fn new(kind: OperationKind) -> Self {
        EffectOperation {
            first: End::Derived,
            last: End::create(kind),
            curve: EffectCurve::Linear,
            interpolation: Interpolation::Srgb,
        }
    }

    /// The operation of its set ends; None when both are derived
    pub fn get_kind(&self) -> Option<OperationKind> {
        self.first.get_kind().or(self.last.get_kind())
    }

    /// Changes both ends to another operation
    pub fn set_kind(&mut self, kind: OperationKind) {
        self.first = self.first.convert(kind);
        self.last = self.last.convert(kind);
    }

    /// The set end of the palette `position` among the effect's `count`;
    /// None when both ends are derived or of different operations, which
    /// leaves colors unchanged
    pub fn get_target(&self, position: usize, count: usize) -> Option<End> {
        let count = count.max(1);
        // The distance from the normal palette, at 0, to the last, at 1
        let get_from_normal =
            |position: usize| self.curve.get_amount((position + 1) as f32 / count as f32).clamp(0f32, 1f32);
        match (self.first, self.last) {
            (End::Derived, End::Derived) => None,
            (first, _) if count == 1 && first != End::Derived => Some(first),
            (End::Derived, last) => Some(last.set_amount(last.get_amount()? * get_from_normal(position))),
            (first, End::Derived) => {
                let start = get_from_normal(0);
                let scale = match start > 0f32 {
                    true => get_from_normal(position) / start,
                    false => 1f32,
                };
                Some(first.set_amount((first.get_amount()? * scale).min(1f32)))
            }
            (first, last) => {
                let along = self
                    .curve
                    .get_amount(position as f32 / (count - 1) as f32)
                    .clamp(0f32, 1f32);
                first.interpolate(last, along, self.interpolation)
            }
        }
    }

    /// The color after the operation's `target`, from `get_target`
    pub fn apply(&self, color: [u8; 3], target: End) -> [u8; 3] {
        target.apply(color, self.interpolation)
    }
}

fn write_inner<T: Serialize, S: serde::Serializer>(value: &Option<T>, serializer: S) -> Result<S::Ok, S::Error> {
    match value {
        Some(value) => value.serialize(serializer),
        None => serializer.serialize_none(),
    }
}

/// An effect's stacks of operations, applied in order, where they differ
/// from the game's: for every color and for single ranges. A range's stack
/// replaces the one for every color as a whole; an empty stack leaves the
/// colors unchanged.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectSettings {
    /// Replaces the game's operations for every color
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "write_inner")]
    pub default: Option<Vec<EffectOperation>>,
    /// Replaces the stack for every color for the core colors of a range,
    /// by its name
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub ranges: IndexMap<String, Vec<EffectOperation>>,
}

impl EffectSettings {
    pub fn is_empty(&self) -> bool {
        self.default.is_none() && self.ranges.is_empty()
    }
}

/// The extra palettes of an edit: their layout, where they are exported
/// and the settings that differ from the built-in ones. Settings of
/// effects the layout does not have are kept and ignored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Effects {
    pub layout: PlaypalLayout,
    /// Where the PLAYPAL is written, relative to the edit file: a WAD when
    /// it ends in `.wad`, otherwise the bare lump
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "write_inner")]
    pub output: Option<String>,
    /// Spread each effect over the palettes the games show, leaving out
    /// those they never pick, which repeat the first shown one. Off, the
    /// built-in settings give the games' own palettes.
    #[serde(default, skip_serializing_if = "is_default")]
    pub skip_unused: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<Effect, EffectSettings>,
}

impl Effects {
    pub fn new(layout: PlaypalLayout) -> Self {
        Effects {
            layout,
            output: None,
            skip_unused: false,
            settings: BTreeMap::new(),
        }
    }

    /// The position and count that the palette `position` of `group` is
    /// made with: among the palettes shown when skipping unused ones
    pub fn get_place(&self, group: EffectGroup, position: usize) -> (usize, usize) {
        match self.skip_unused && group.unused > 0 && group.count > group.unused {
            true => (position.saturating_sub(group.unused), group.count - group.unused),
            false => (position, group.count),
        }
    }

    /// The operations of `effect` for colors of the range named `range`
    /// (None: colors in no range, and the stack for every color)
    pub fn resolve(&self, effect: Effect, range: Option<&str>) -> Vec<EffectOperation> {
        let settings = self.settings.get(&effect);
        if let Some(stack) = range.and_then(|range| settings?.ranges.get(range)) {
            return stack.clone();
        }
        settings
            .and_then(|settings| settings.default.clone())
            .unwrap_or_else(|| effect.get_built_in())
    }

    /// Problems with the settings of the layout's effects: ranges that do
    /// not exist, amounts outside 0 to 1, exponents not above 0, scales
    /// below 0, both ends derived or of different operations
    pub fn check(&self, definitions: &[RangeDefinition]) -> Vec<String> {
        let mut problems = vec![];
        for group in self.layout.get_groups() {
            let Some(settings) = self.settings.get(&group.effect) else {
                continue;
            };
            let name = group.effect.get_name();
            let check_stack = |problems: &mut Vec<String>, place: &str, stack: &[EffectOperation]| {
                for (position, operation) in stack.iter().enumerate() {
                    let place = format!("{name}{place}, operation {}", position + 1);
                    for (end, value) in [("first", operation.first), ("last", operation.last)] {
                        if let Some(amount) = value.get_amount()
                            && !(0f32..=1f32).contains(&amount)
                        {
                            problems.push(format!("{place}: {end} amount {amount} is outside 0 to 1"));
                        }
                        if let End::Chroma { scale, .. } = value
                            && scale < 0f32
                        {
                            problems.push(format!("{place}: {end} chroma scale {scale} is below 0"));
                        }
                        if let End::Lightness { scale, .. } = value
                            && scale < 0f32
                        {
                            problems.push(format!("{place}: {end} lightness scale {scale} is below 0"));
                        }
                    }
                    if let EffectCurve::Gamma { exponent } = operation.curve
                        && exponent <= 0f32
                    {
                        problems.push(format!("{place}: the curve's exponent must be above 0"));
                    }
                    match (operation.first.get_kind(), operation.last.get_kind()) {
                        (None, None) => {
                            problems.push(format!("{place}: the first and last palettes cannot both be derived"))
                        }
                        (Some(first), Some(last)) if first != last => {
                            problems.push(format!("{place}: the first and last palettes are different operations"))
                        }
                        _ => (),
                    }
                }
            };
            if let Some(stack) = &settings.default {
                check_stack(&mut problems, "", stack);
            }
            for (range, stack) in &settings.ranges {
                if !definitions.iter().any(|definition| definition.name == *range) {
                    problems.push(format!("{name}: no range named \"{range}\""));
                }
                check_stack(&mut problems, &format!(" in {range}"), stack);
            }
        }
        problems
    }
}

/// The colors of one of an effect's palettes, `position` among its
/// `count`, from the normal palette's 8-bit colors. Each color takes the
/// operations of the range whose core holds it, in order.
pub fn create_effect_palette(
    colors: &[[u8; 3]],
    definitions: &[RangeDefinition],
    effects: &Effects,
    group: EffectGroup,
    position: usize,
) -> Vec<[u8; 3]> {
    let (position, count) = effects.get_place(group, position);
    // Each range's operations with their targets, and last those for
    // colors in no range
    let stacks: Vec<Vec<(EffectOperation, Option<End>)>> = definitions
        .iter()
        .map(|definition| Some(definition.name.as_str()))
        .chain([None])
        .map(|range| {
            effects
                .resolve(group.effect, range)
                .into_iter()
                .map(|operation| (operation, operation.get_target(position, count)))
                .collect()
        })
        .collect();
    colors
        .iter()
        .enumerate()
        .map(|(index, color)| {
            let range = definitions
                .iter()
                .position(|definition| definition.core.contains(&index))
                .unwrap_or(definitions.len());
            stacks[range].iter().fold(*color, |color, (operation, target)| match target {
                Some(target) => operation.apply(color, *target),
                None => color,
            })
        })
        .collect()
}

/// Every palette of the layout: the normal one first, then each effect's
pub fn create_playpal(colors: &[[u8; 3]], definitions: &[RangeDefinition], effects: &Effects) -> Vec<Vec<[u8; 3]>> {
    let mut palettes = vec![colors.to_vec(); effects.layout.get_palette_count()];
    for group in effects.layout.get_groups() {
        for position in 0..group.count {
            palettes[group.first + position] = create_effect_palette(colors, definitions, effects, *group, position);
        }
    }
    palettes
}

#[derive(Clone, Copy)]
enum Rounding {
    Nearest,
    TowardsZero,
}

/// Below this Oklch chroma a color's hue counts for less, down to nothing
/// for grays, and it takes on the other color's hue instead
const HUE_CHROMA: f32 = 0.02;

/// The color `amount` of the way from `from` to `to`
fn mix(from: [u8; 3], to: [u8; 3], amount: f32, interpolation: Interpolation, rounding: Rounding) -> [u8; 3] {
    match interpolation {
        Interpolation::Srgb => std::array::from_fn(|channel| {
            let change = (to[channel] as f64 - from[channel] as f64) * amount as f64;
            // The amounts that give whole changes, such as 3/9 of 9, are
            // not exact in floating point, so they are nudged before
            // truncating; real fractions are at least 1/10 from whole
            let value = match rounding {
                Rounding::Nearest => (from[channel] as f64 + change).round(),
                Rounding::TowardsZero => from[channel] as f64 + (change.abs() + 1e-3).trunc() * change.signum(),
            };
            value.clamp(0f64, 255f64) as u8
        }),
        Interpolation::Oklab => {
            let mixed = get_color(from).mix(&get_color(to), amount);
            get_rgb8(get_fitted(&mixed, Oklcha::from_color_unclamped(mixed.inner), false))
        }
        Interpolation::Oklch { hue } => {
            let (start, end): (Oklcha, Oklcha) = (get_color(from).inner.into_color(), get_color(to).inner.into_color());
            let start_hue = get_weighted_hue(&start, &end);
            let end_hue = get_weighted_hue(&end, &start);
            let turn = get_hue_change(start_hue, end_hue, hue);
            let mixed = Oklcha::new(
                start.l + (end.l - start.l) * amount,
                start.chroma + (end.chroma - start.chroma) * amount,
                start_hue + turn * amount,
                1f32,
            );
            get_rgb8(get_fitted(&get_color(from), mixed, false))
        }
    }
}

fn get_color(rgb: [u8; 3]) -> ConvertibleColor {
    ConvertibleColor::from_rgba8([rgb[0], rgb[1], rgb[2], 255])
}

fn get_rgb8(color: ConvertibleColor) -> [u8; 3] {
    let [red, green, blue, _] = color.get_rgba8();
    [red, green, blue]
}

/// The hue of `color`, turned towards the hue of `other` the closer it is
/// to gray, as a gray has no hue of its own
fn get_weighted_hue(color: &Oklcha, other: &Oklcha) -> f32 {
    let own = color.hue.into_positive_degrees();
    let weight = (color.chroma / HUE_CHROMA).min(1f32);
    let towards = get_hue_change(own, other.hue.into_positive_degrees(), HuePath::Shorter);
    own + towards * (1f32 - weight)
}

/// The turn in degrees from hue `from` to hue `to` along `path`
fn get_hue_change(from: f32, to: f32, path: HuePath) -> f32 {
    let increase = (to - from).rem_euclid(360f32);
    // Hues equal but for rounding do not turn a whole circle
    if increase < 1e-3 || increase > 360f32 - 1e-3 {
        return 0f32;
    }
    match path {
        HuePath::Increasing => increase,
        HuePath::Decreasing => increase - 360f32,
        HuePath::Shorter if increase > 180f32 => increase - 360f32,
        HuePath::Shorter => increase,
        HuePath::Longer if increase <= 180f32 => increase - 360f32,
        HuePath::Longer => increase,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get_ramp() -> Vec<[u8; 3]> {
        (0..=255u8).map(|value| [value, 255 - value, value / 2]).collect()
    }

    #[test]
    fn layouts_number_their_palettes() {
        assert_eq!(PlaypalLayout::Doom.get_palette_count(), 14);
        assert_eq!(PlaypalLayout::Hexen.get_palette_count(), 28);
        assert_eq!(PlaypalLayout::Hexen.get_palette_effect(0), None);
        let (group, position) = PlaypalLayout::Hexen.get_palette_effect(23).unwrap();
        assert_eq!((group.effect, position), (Effect::Wraithverge, 1));
    }

    #[test]
    fn srgb_mixes_truncate_the_change_towards_zero() {
        let mix_one = |from: u8, to: u8, amount: f32| mix([from; 3], [to; 3], amount, Interpolation::Srgb, Rounding::TowardsZero)[0];
        // 100 + 155/9 = 117.2; 100 - 100/9 = 88.9
        assert_eq!(mix_one(100, 255, 1f32 / 9f32), 117);
        assert_eq!(mix_one(100, 0, 1f32 / 9f32), 89);
        // Whole changes stay whole despite the inexact amount
        assert_eq!(mix_one(0, 9, 3f32 / 9f32), 3);
        assert_eq!(mix_one(255, 0, 0.6), 102);
    }

    #[test]
    fn effects_reproduce_the_built_in_formula() {
        let colors = get_ramp();
        let effects = Effects::new(PlaypalLayout::Hexen);
        let palettes = create_playpal(&colors, &[], &effects);
        assert_eq!(palettes.len(), 28);
        assert_eq!(palettes[0], colors);
        let expect = |color: [u8; 3], target: [i32; 3], numerator: i32, denominator: i32| -> [u8; 3] {
            std::array::from_fn(|channel| {
                (color[channel] as i32 + (target[channel] - color[channel] as i32) * numerator / denominator) as u8
            })
        };
        for (index, color) in colors.iter().enumerate() {
            for step in 1..=8 {
                assert_eq!(palettes[step][index], expect(*color, [255, 0, 0], step as i32, 9), "damage {step} of {color:?}");
                assert_eq!(palettes[12 + step][index], expect(*color, [44, 92, 36], step as i32, 10), "poison {step} of {color:?}");
            }
            for step in 1..=4 {
                assert_eq!(palettes[8 + step][index], expect(*color, [215, 186, 69], step as i32, 8));
            }
            // The middle target between (150, 110, 0) and (100, 73, 0)
            assert_eq!(palettes[26][index], expect(*color, [125, 92, 0], 1, 2));
            assert_eq!(palettes[23][index], expect(*color, [100, 100, 100], 1, 2));
        }
    }

    #[test]
    fn ranges_replace_the_stack() {
        let definitions = vec![RangeDefinition {
            name: "Lights".to_string(),
            core: vec![1],
            ..Default::default()
        }];
        let mut effects = Effects::new(PlaypalLayout::Doom);
        let settings = effects.settings.entry(Effect::Damage).or_default();
        let black = EffectOperation {
            first: End::Mix { color: [0, 0, 0], amount: 1f32 },
            ..EffectOperation::new(OperationKind::Mix)
        };
        settings.default = Some(vec![black]);
        // The lights are left as they are
        settings.ranges.insert("Lights".to_string(), vec![]);
        let colors = [[200, 200, 200], [100, 100, 100]];
        let damage = PlaypalLayout::Doom.get_group(Effect::Damage).unwrap();
        let first = create_effect_palette(&colors, &definitions, &effects, damage, 0);
        assert_eq!(first, [[0, 0, 0], [100, 100, 100]]);
        assert!(effects.check(&definitions).is_empty());
        assert_eq!(effects.check(&[]), ["Damage: no range named \"Lights\""]);
    }

    #[test]
    fn derived_ends_lie_on_the_gradient_from_the_normal_palette() {
        let operation = |first: End, last: End, curve: EffectCurve| EffectOperation {
            first,
            last,
            curve,
            interpolation: Interpolation::Srgb,
        };
        let red = End::Mix { color: [255, 0, 0], amount: 0.1 };
        let amounts = |operation: EffectOperation| -> Vec<f32> {
            (0..4)
                .map(|position| operation.get_target(position, 4).unwrap().get_amount().unwrap())
                .collect()
        };
        let continued = amounts(operation(red, End::Derived, EffectCurve::Linear));
        assert!(continued.iter().zip([0.1, 0.2, 0.3, 0.4]).all(|(a, b)| (a - b).abs() < 1e-6), "{continued:?}");
        let last = End::Mix { color: [255, 0, 0], amount: 0.8 };
        let reached = amounts(operation(End::Derived, last, EffectCurve::Gamma { exponent: 2f32 }));
        let expected = [1f32, 4f32, 9f32, 16f32].map(|square| 0.8 * square / 16f32);
        assert!(reached.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-6), "{reached:?}");
        // Continuing past full strength stops there
        let strong = amounts(operation(End::Mix { color: [0; 3], amount: 0.4 }, End::Derived, EffectCurve::Linear));
        assert_eq!(strong[3], 1f32);
        assert_eq!(operation(End::Derived, End::Derived, EffectCurve::Linear).get_target(0, 4), None);
        let mut effects = Effects::new(PlaypalLayout::Doom);
        let both_derived = operation(End::Derived, End::Derived, EffectCurve::Linear);
        let mixed_kinds = operation(red, End::create(OperationKind::Hue), EffectCurve::Linear);
        effects.settings.entry(Effect::Damage).or_default().default = Some(vec![both_derived, mixed_kinds]);
        assert_eq!(
            effects.check(&[]),
            [
                "Damage, operation 1: the first and last palettes cannot both be derived",
                "Damage, operation 2: the first and last palettes are different operations",
            ]
        );
    }

    #[test]
    fn operations_change_what_they_say() {
        let operation = |last: End| EffectOperation {
            first: End::Derived,
            last,
            curve: EffectCurve::Linear,
            interpolation: Interpolation::Srgb,
        };
        let apply = |operation: EffectOperation, color: [u8; 3]| operation.apply(color, operation.get_target(1, 2).unwrap());
        let lch = |rgb: [u8; 3]| Oklcha::from_color_unclamped(get_color(rgb).inner);
        let orange = [200, 120, 40];
        // Full amount at the last of two palettes
        let turned = apply(operation(End::Hue { degrees: 60f32, amount: 1f32 }), orange);
        let turn = lch(turned).hue.into_positive_degrees() - lch(orange).hue.into_positive_degrees();
        assert!((turn - 60f32).abs() < 2f32, "{turn}");
        let gray = apply(operation(End::Chroma { scale: 0f32, amount: 1f32 }), orange);
        assert!(lch(gray).chroma < 0.01, "{gray:?}");
        let lighter = apply(operation(End::Lightness { scale: 1f32, add: 10f32, amount: 1f32 }), orange);
        let raised = get_color(lighter).get_perceived_lightness() - get_color(orange).get_perceived_lightness();
        assert!((raised - 10f32).abs() < 1f32, "{raised}");
        // A red filter keeps red and removes green and blue
        let filtered = apply(operation(End::Multiply { color: [255, 0, 0], amount: 1f32 }), orange);
        assert_eq!(filtered, [200, 0, 0]);
        // Half the amount at the first of two palettes, derived
        let half = operation(End::Hue { degrees: 60f32, amount: 1f32 }).get_target(0, 2).unwrap();
        assert_eq!(half, End::Hue { degrees: 60f32, amount: 0.5 });
    }

    #[test]
    fn lightness_scales_and_stops_at_the_lightest_color_of_its_chroma() {
        let operation = |scale: f32| EffectOperation {
            first: End::Lightness { scale, add: 0f32, amount: 1f32 },
            last: End::Derived,
            curve: EffectCurve::Linear,
            interpolation: Interpolation::Srgb,
        };
        let apply = |scale: f32, color: [u8; 3]| {
            let operation = operation(scale);
            operation.apply(color, operation.get_target(0, 1).unwrap())
        };
        let lightness = |rgb: [u8; 3]| get_color(rgb).get_perceived_lightness();
        // A dark gray doubles in lightness
        let gray = [50, 50, 50];
        let doubled = lightness(apply(2f32, gray)) / lightness(gray);
        assert!((doubled - 2f32).abs() < 0.05, "{doubled}");
        // A saturated red cannot double: it keeps chroma and hue and gets
        // as light as it can, so a channel reaches the top
        let red = [200, 20, 20];
        let raised = apply(2f32, red);
        let (before, after) = (get_color(red).generate_cam16(), get_color(raised).generate_cam16());
        assert!((after.chroma - before.chroma).abs() < 1.5, "{before:?} {after:?}");
        assert!((after.hue.into_degrees() - before.hue.into_degrees()).abs() < 1.5, "{before:?} {after:?}");
        assert!(lightness(raised) > lightness(red) + 5f32, "{raised:?}");
        assert!(raised.contains(&255), "{raised:?}");
        // Asking for even more changes nothing further
        assert_eq!(apply(4f32, red), raised);
        // Files from before the scale keep lightness as it was
        let older: End = ron::from_str("Lightness(add: 5.0, amount: 1.0)").unwrap();
        assert_eq!(older, End::Lightness { scale: 1f32, add: 5f32, amount: 1f32 });
    }

    #[test]
    fn hue_mixes_turn_towards_the_target_hue() {
        let operation = |hue: f32, amount: f32, path: HuePath| EffectOperation {
            first: End::HueMix { hue, amount },
            last: End::Derived,
            curve: EffectCurve::Linear,
            interpolation: Interpolation::Oklch { hue: path },
        };
        let apply = |operation: EffectOperation, color: [u8; 3]| operation.apply(color, operation.get_target(0, 1).unwrap());
        let lch = |rgb: [u8; 3]| Oklcha::from_color_unclamped(get_color(rgb).inner);
        let orange = [200, 120, 40];
        let start = lch(orange).hue.into_positive_degrees();
        let target = (start + 100f32).rem_euclid(360f32);
        // In full the hue arrives, keeping lightness
        let arrived = lch(apply(operation(target, 1f32, HuePath::Shorter), orange));
        let difference = get_hue_change(arrived.hue.into_positive_degrees(), target, HuePath::Shorter);
        assert!(difference.abs() < 2f32, "{difference}");
        assert!((arrived.l - lch(orange).l).abs() < 0.01, "{arrived:?}");
        // Half way goes half the turn, the way asked
        for (path, turn) in [(HuePath::Shorter, 50f32), (HuePath::Longer, -130f32)] {
            let half = lch(apply(operation(target, 0.5, path), orange)).hue.into_positive_degrees();
            let turned = get_hue_change(start, half, HuePath::Shorter);
            assert!((turned - turn).abs() < 3f32, "{path:?} {turned}");
        }
        // Between first and last the target hue moves along the path too
        let between = EffectOperation {
            first: End::HueMix { hue: 350f32, amount: 1f32 },
            last: End::HueMix { hue: 30f32, amount: 1f32 },
            ..operation(0f32, 1f32, HuePath::Shorter)
        };
        assert_eq!(between.get_target(1, 3), Some(End::HueMix { hue: 10f32, amount: 1f32 }));
        // A color gives its hue when an operation becomes a hue mix
        let converted = End::Mix { color: orange, amount: 0.5 }.convert(OperationKind::HueMix);
        assert!(matches!(converted, End::HueMix { hue, amount: 0.5 } if (hue - start).abs() < 0.01), "{converted:?}");
    }

    #[test]
    fn stacks_apply_in_order() {
        let mut effects = Effects::new(PlaypalLayout::Doom);
        let to_white = EffectOperation {
            first: End::Mix { color: [255, 255, 255], amount: 1f32 },
            last: End::Derived,
            ..EffectOperation::new(OperationKind::Mix)
        };
        let filter = EffectOperation {
            first: End::Multiply { color: [255, 0, 0], amount: 1f32 },
            last: End::Derived,
            ..EffectOperation::new(OperationKind::Multiply)
        };
        effects.settings.entry(Effect::Radiation).or_default().default = Some(vec![to_white, filter]);
        let radiation = PlaypalLayout::Doom.get_group(Effect::Radiation).unwrap();
        assert_eq!(create_effect_palette(&[[0, 90, 0]], &[], &effects, radiation, 0), [[255, 0, 0]]);
    }

    #[test]
    fn converting_keeps_the_amount_and_color() {
        let mix = End::Mix { color: [1, 2, 3], amount: 0.25 };
        assert_eq!(mix.convert(OperationKind::Multiply), End::Multiply { color: [1, 2, 3], amount: 0.25 });
        assert_eq!(mix.convert(OperationKind::Hue).get_amount(), Some(0.25));
        assert_eq!(End::Derived.convert(OperationKind::Hue), End::Derived);
    }

    #[test]
    fn unused_palettes_can_be_left_out_of_the_gradient() {
        let colors = [[0u8, 0, 0]];
        let mut effects = Effects::new(PlaypalLayout::Doom);
        let damage = PlaypalLayout::Doom.get_group(Effect::Damage).unwrap();
        let red = |effects: &Effects, position: usize| create_effect_palette(&colors, &[], effects, damage, position)[0][0];
        // 255·k/9, truncated
        assert_eq!((0..8).map(|position| red(&effects, position)).collect::<Vec<_>>(), [28, 56, 85, 113, 141, 170, 198, 226]);
        effects.skip_unused = true;
        // The seven shown palettes reach 8/9 of red in even steps of 1/7 of
        // it; the unused first repeats the second
        let skipped: Vec<u8> = (0..8).map(|position| red(&effects, position)).collect();
        assert_eq!(skipped, [32, 32, 64, 97, 129, 161, 194, 226]);
        let wraithverge = PlaypalLayout::Hexen.get_group(Effect::Wraithverge).unwrap();
        assert_eq!(effects.get_place(wraithverge, 0), (0, 3));
    }

    #[test]
    fn oklch_mixes_keep_their_chroma_on_the_way() {
        // Opposite hues: the straight line passes close to gray
        let (blue, yellow) = ([40, 40, 230], [230, 220, 40]);
        let through_oklch = mix(blue, yellow, 0.5, Interpolation::Oklch { hue: HuePath::Shorter }, Rounding::Nearest);
        let through_oklab = mix(blue, yellow, 0.5, Interpolation::Oklab, Rounding::Nearest);
        let chroma = |rgb: [u8; 3]| Oklcha::from_color_unclamped(get_color(rgb).inner).chroma;
        assert!(chroma(through_oklch) > 2f32 * chroma(through_oklab), "{through_oklch:?} {through_oklab:?}");
    }

    #[test]
    fn grays_take_the_other_colors_hue() {
        let gray = Oklcha::from_color_unclamped(get_color([128, 128, 128]).inner);
        let red = Oklcha::from_color_unclamped(get_color([200, 30, 30]).inner);
        let hue = get_weighted_hue(&gray, &red);
        assert!((hue - red.hue.into_positive_degrees()).abs() < 0.01);
        let halfway = mix([128; 3], [200, 30, 30], 0.5, Interpolation::Oklch { hue: HuePath::Longer }, Rounding::Nearest);
        assert!(halfway[0] > halfway[2], "{halfway:?}");
    }

    #[test]
    fn hue_paths_turn_the_way_asked() {
        assert_eq!(get_hue_change(350f32, 10f32, HuePath::Shorter), 20f32);
        assert_eq!(get_hue_change(350f32, 10f32, HuePath::Longer), -340f32);
        assert_eq!(get_hue_change(10f32, 350f32, HuePath::Increasing), 340f32);
        assert_eq!(get_hue_change(10f32, 350f32, HuePath::Decreasing), -20f32);
    }
}
