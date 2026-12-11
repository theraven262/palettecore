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
use palette::{IntoColor, Oklcha, convert::FromColorUnclamped};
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

    /// The settings that reproduce the game's own palettes
    pub fn get_built_in(self) -> ResolvedEffect {
        let target = |color: [u8; 3], amount: f32| End::Target { color, amount };
        let (first, last) = match self {
            // The game's palettes go evenly from the normal palette to the
            // last: 1/9 to 8/9 of red, 1/8 to 4/8 of gold, 1/10 to 8/10
            Effect::Damage => (End::Derived, target([255, 0, 0], 8f32 / 9f32)),
            Effect::Pickup => (End::Derived, target([215, 186, 69], 0.5)),
            // The game's palette was made with a green of 256, one more than
            // a color can hold, so 40 of its values are one higher than these
            Effect::Radiation => (target([0, 255, 0], 0.125), End::Derived),
            Effect::Poison => (End::Derived, target([44, 92, 36], 0.8)),
            Effect::Ice => (target([0, 0, 224], 0.5), End::Derived),
            Effect::Wraithverge => (target([130, 130, 130], 0.5), target([70, 70, 70], 0.5)),
            Effect::Bloodscourge => (target([150, 110, 0], 0.5), target([100, 73, 0], 0.5)),
        };
        ResolvedEffect {
            first,
            last,
            curve: EffectCurve::Linear,
            interpolation: Interpolation::Srgb,
        }
    }
}

/// What a color is mixed towards, and how far: 0 keeps the color, 1 gives
/// the target
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Target {
    pub color: [u8; 3],
    pub amount: f32,
}

/// An effect's first or last palette
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum End {
    /// On the gradient between the normal palette, before the first
    /// palette, and the other end: a derived first palette lies 1/count of
    /// the way to the last, a derived last one continues the line from the
    /// normal palette through the first
    Derived,
    /// Mixed towards `color` by `amount`
    Target { color: [u8; 3], amount: f32 },
}

/// How the palettes between an effect's first and last are spread
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum EffectCurve {
    /// Evenly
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
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Interpolation {
    /// A straight mix of the 8-bit values, as the games' palettes were
    /// made: the change is truncated towards zero
    Srgb,
    /// A straight line in Oklab; colors of opposite hues pass through gray
    Oklab,
    /// Lightness and chroma move evenly while the hue turns the way asked,
    /// keeping colors saturated on the way
    Oklch { hue: HuePath },
}

/// The settings an effect gives a color, all of them known
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedEffect {
    pub first: End,
    pub last: End,
    pub curve: EffectCurve,
    pub interpolation: Interpolation,
}

impl ResolvedEffect {
    /// The target of the palette `position` among the effect's `count`;
    /// None when both ends are derived, which leaves colors unchanged
    pub fn get_target(&self, position: usize, count: usize) -> Option<Target> {
        let count = count.max(1);
        // The distance from the normal palette, at 0, to the last, at 1
        let get_from_normal =
            |position: usize| self.curve.get_amount((position + 1) as f32 / count as f32).clamp(0f32, 1f32);
        match (self.first, self.last) {
            (End::Target { color, amount }, _) if count == 1 => Some(Target { color, amount }),
            (End::Derived, End::Target { color, amount }) => Some(Target {
                color,
                amount: amount * get_from_normal(position),
            }),
            (End::Target { color, amount }, End::Derived) => {
                let first = get_from_normal(0);
                let scale = match first > 0f32 {
                    true => get_from_normal(position) / first,
                    false => 1f32,
                };
                Some(Target {
                    color,
                    amount: (amount * scale).min(1f32),
                })
            }
            (End::Target { color: first_color, amount: first }, End::Target { color: last_color, amount: last }) => {
                let along = self
                    .curve
                    .get_amount(position as f32 / (count - 1) as f32)
                    .clamp(0f32, 1f32);
                Some(Target {
                    color: mix(first_color, last_color, along, self.interpolation, Rounding::Nearest),
                    amount: first + (last - first) * along,
                })
            }
            (End::Derived, End::Derived) => None,
        }
    }
}

fn write_inner<T: Serialize, S: serde::Serializer>(value: &Option<T>, serializer: S) -> Result<S::Ok, S::Error> {
    match value {
        Some(value) => value.serialize(serializer),
        None => serializer.serialize_none(),
    }
}

/// Settings of an effect that override those applying otherwise; unset
/// ones are left as they were
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectFields {
    /// The first palette's target. Effects with one palette use only this
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "write_inner")]
    pub first: Option<End>,
    /// The last palette's target
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "write_inner")]
    pub last: Option<End>,
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "write_inner")]
    pub curve: Option<EffectCurve>,
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "write_inner")]
    pub interpolation: Option<Interpolation>,
}

impl EffectFields {
    pub fn is_empty(&self) -> bool {
        *self == EffectFields::default()
    }

    /// Sets what these fields set
    pub fn apply_to(&self, resolved: &mut ResolvedEffect) {
        resolved.first = self.first.unwrap_or(resolved.first);
        resolved.last = self.last.unwrap_or(resolved.last);
        resolved.curve = self.curve.unwrap_or(resolved.curve);
        resolved.interpolation = self.interpolation.unwrap_or(resolved.interpolation);
    }
}

/// An effect's settings for the whole palette and for single ranges
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EffectSettings {
    /// Overrides the built-in settings for every color
    #[serde(default, skip_serializing_if = "EffectFields::is_empty")]
    pub default: EffectFields,
    /// Overrides the defaults for the core colors of a range, by its name
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub ranges: IndexMap<String, EffectFields>,
}

impl EffectSettings {
    pub fn is_empty(&self) -> bool {
        self.default.is_empty() && self.ranges.is_empty()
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
    #[serde(default, skip_serializing_if = "is_false")]
    pub skip_unused: bool,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub settings: BTreeMap<Effect, EffectSettings>,
}

fn is_false(value: &bool) -> bool {
    !*value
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

    /// The settings of `effect` for colors of the range named `range`
    /// (None: colors in no range, and the defaults)
    pub fn resolve(&self, effect: Effect, range: Option<&str>) -> ResolvedEffect {
        let mut resolved = effect.get_built_in();
        if let Some(settings) = self.settings.get(&effect) {
            settings.default.apply_to(&mut resolved);
            if let Some(fields) = range.and_then(|range| settings.ranges.get(range)) {
                fields.apply_to(&mut resolved);
            }
        }
        resolved
    }

    /// Problems with the settings of the layout's effects: ranges that do
    /// not exist, amounts outside 0 to 1, exponents not above 0, both ends
    /// derived
    pub fn check(&self, definitions: &[RangeDefinition]) -> Vec<String> {
        let mut problems = vec![];
        for group in self.layout.get_groups() {
            let Some(settings) = self.settings.get(&group.effect) else {
                continue;
            };
            let name = group.effect.get_name();
            let check_fields = |problems: &mut Vec<String>, place: &str, fields: &EffectFields| {
                for (end, target) in [("first", &fields.first), ("last", &fields.last)] {
                    if let Some(End::Target { amount, .. }) = target
                        && !(0f32..=1f32).contains(amount)
                    {
                        problems.push(format!("{name}{place}: {end} amount {amount} is outside 0 to 1"));
                    }
                }
                if let Some(EffectCurve::Gamma { exponent }) = fields.curve
                    && exponent <= 0f32
                {
                    problems.push(format!("{name}{place}: the curve's exponent must be above 0"));
                }
            };
            let check_ends = |problems: &mut Vec<String>, place: &str, range: Option<&str>| {
                if self.resolve(group.effect, range).get_target(0, group.count).is_none() {
                    problems.push(format!("{name}{place}: the first and last palettes cannot both be derived"));
                }
            };
            check_fields(&mut problems, "", &settings.default);
            check_ends(&mut problems, "", None);
            for (range, fields) in &settings.ranges {
                if !definitions.iter().any(|definition| definition.name == *range) {
                    problems.push(format!("{name}: no range named \"{range}\""));
                }
                check_fields(&mut problems, &format!(" in {range}"), fields);
                check_ends(&mut problems, &format!(" in {range}"), Some(range));
            }
        }
        problems
    }
}

/// The colors of one of an effect's palettes, `position` among its
/// `count`, from the normal palette's 8-bit colors. Each color takes the
/// settings of the range whose core holds it.
pub fn create_effect_palette(
    colors: &[[u8; 3]],
    definitions: &[RangeDefinition],
    effects: &Effects,
    group: EffectGroup,
    position: usize,
) -> Vec<[u8; 3]> {
    let resolved: Vec<ResolvedEffect> = (0..definitions.len())
        .map(|range| effects.resolve(group.effect, Some(&definitions[range].name)))
        .collect();
    let default = effects.resolve(group.effect, None);
    let (position, count) = effects.get_place(group, position);
    let targets: Vec<Option<Target>> = resolved
        .iter()
        .chain([&default])
        .map(|effect| effect.get_target(position, count))
        .collect();
    colors
        .iter()
        .enumerate()
        .map(|(index, color)| {
            let range = definitions
                .iter()
                .position(|definition| definition.core.contains(&index))
                .unwrap_or(resolved.len());
            let effect = resolved.get(range).unwrap_or(&default);
            match targets[range] {
                Some(target) => mix(
                    *color,
                    target.color,
                    target.amount.clamp(0f32, 1f32),
                    effect.interpolation,
                    Rounding::TowardsZero,
                ),
                None => *color,
            }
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
    fn ranges_override_the_defaults() {
        let definitions = vec![RangeDefinition {
            name: "Lights".to_string(),
            core: vec![1],
            ..Default::default()
        }];
        let mut effects = Effects::new(PlaypalLayout::Doom);
        let settings = effects.settings.entry(Effect::Damage).or_default();
        settings.default.first = Some(End::Target { color: [0, 0, 0], amount: 1f32 });
        settings.ranges.insert(
            "Lights".to_string(),
            EffectFields {
                first: Some(End::Target { color: [0, 0, 255], amount: 0f32 }),
                ..Default::default()
            },
        );
        let colors = [[200, 200, 200], [100, 100, 100]];
        let damage = PlaypalLayout::Doom.get_group(Effect::Damage).unwrap();
        let first = create_effect_palette(&colors, &definitions, &effects, damage, 0);
        assert_eq!(first, [[0, 0, 0], [100, 100, 100]]);
        assert!(effects.check(&definitions).is_empty());
        assert_eq!(effects.check(&[]), ["Damage: no range named \"Lights\""]);
    }

    #[test]
    fn derived_ends_lie_on_the_gradient_from_the_normal_palette() {
        let effect = |first: End, last: End, curve: EffectCurve| ResolvedEffect {
            first,
            last,
            curve,
            interpolation: Interpolation::Srgb,
        };
        let red = End::Target { color: [255, 0, 0], amount: 0.1 };
        let amounts = |effect: ResolvedEffect| -> Vec<f32> {
            (0..4).map(|position| effect.get_target(position, 4).unwrap().amount).collect()
        };
        let continued = amounts(effect(red, End::Derived, EffectCurve::Linear));
        assert!(continued.iter().zip([0.1, 0.2, 0.3, 0.4]).all(|(a, b)| (a - b).abs() < 1e-6), "{continued:?}");
        let reached = amounts(effect(End::Derived, End::Target { color: [255, 0, 0], amount: 0.8 }, EffectCurve::Gamma { exponent: 2f32 }));
        let expected = [1f32, 4f32, 9f32, 16f32].map(|square| 0.8 * square / 16f32);
        assert!(reached.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-6), "{reached:?}");
        // Continuing past full strength stops there
        let strong = amounts(effect(End::Target { color: [0; 3], amount: 0.4 }, End::Derived, EffectCurve::Linear));
        assert_eq!(strong[3], 1f32);
        assert_eq!(effect(End::Derived, End::Derived, EffectCurve::Linear).get_target(0, 4), None);
        let mut effects = Effects::new(PlaypalLayout::Doom);
        effects.settings.entry(Effect::Damage).or_default().default.last = Some(End::Derived);
        assert_eq!(effects.check(&[]), ["Damage: the first and last palettes cannot both be derived"]);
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
