//! Editing the colors of a palette: the one place where colors are changed
//! directly rather than chosen by index. Edits are a stack of steps, each an
//! operation weighted per index, so that the palette can be rebuilt from its
//! source at any time.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use palette::{IntoColor, IsWithinBounds, Mix, Oklaba, Oklcha, Srgb, convert::FromColorUnclamped};
use serde::{Deserialize, Serialize};

use crate::color::ConvertibleColor;
use crate::color_palette::RangeDefinition;

mod effects;
mod output;
mod playback;
mod preview;

pub use effects::{
    Effect, EffectCurve, EffectGroup, EffectOperation, EffectSettings, Effects, End, HuePath, Interpolation,
    OperationKind, PlaypalLayout, create_effect_palette, create_playpal,
};
pub use playback::{Animation, LEAD_TICS, TICS_PER_SECOND};
pub use output::{PaletteFormat, save_colors, save_playpal};
pub use preview::{IndexSource, PreviewImage, read_preview_image};

/// A number an operation uses: the same for every index, or varying along
/// a range's core colors from the darkest to the lightest
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Setting {
    Constant(f32),
    /// `start` at the darkest core color of the range and `end` at the
    /// lightest, evenly through the core colors between; other indices,
    /// extensions included, take the value of their lightness within the
    /// core's
    Along { range: String, start: f32, end: f32 },
}

impl Default for Setting {
    fn default() -> Self {
        Setting::Constant(0f32)
    }
}

fn is_true(value: &bool) -> bool {
    *value
}

fn get_true() -> bool {
    true
}

/// What a step does to each color
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Operation {
    /// Adds to perceived lightness, on its scale of 0 to 100, keeping hue
    /// and reducing chroma where the result would leave sRGB
    Lightness { add: Setting },
    /// Turns the Oklch hue by degrees
    Hue {
        rotate: Setting,
        #[serde(default = "get_true", skip_serializing_if = "is_true")]
        keep_lightness: bool,
    },
    /// Sets the Oklch hue, in degrees; along a range the hue turns from
    /// start to end the way the numbers go, so 350 to 370 passes red and
    /// 350 to 10 every other hue. Grays have no hue and stay gray
    SetHue {
        hue: Setting,
        #[serde(default = "get_true", skip_serializing_if = "is_true")]
        keep_lightness: bool,
    },
    /// Multiplies the Oklch chroma
    Chroma {
        scale: Setting,
        #[serde(default = "get_true", skip_serializing_if = "is_true")]
        keep_lightness: bool,
    },
    /// Mixes towards a color in Oklab by an amount from 0 to 1
    Tint {
        color: [u8; 3],
        amount: Setting,
        #[serde(default = "get_true", skip_serializing_if = "is_true")]
        keep_lightness: bool,
    },
    /// Sets indices to exact colors; indices not listed keep theirs
    Replace { colors: BTreeMap<usize, [u8; 3]> },
}

impl Operation {
    pub fn get_name(&self) -> &'static str {
        match self {
            Operation::Lightness { .. } => "Lightness",
            Operation::Hue { .. } => "Hue",
            Operation::SetHue { .. } => "Set hue",
            Operation::Chroma { .. } => "Chroma",
            Operation::Tint { .. } => "Tint",
            Operation::Replace { .. } => "Replace",
        }
    }

    /// Each kind of operation, with settings that change nothing where the
    /// operation has such settings
    pub fn create_all() -> Vec<Operation> {
        vec![
            Operation::Lightness { add: Setting::Constant(0f32) },
            Operation::Hue { rotate: Setting::Constant(0f32), keep_lightness: true },
            Operation::SetHue { hue: Setting::Constant(30f32), keep_lightness: true },
            Operation::Chroma { scale: Setting::Constant(1f32), keep_lightness: true },
            Operation::Tint { color: [255, 255, 255], amount: Setting::Constant(0f32), keep_lightness: true },
            Operation::Replace { colors: BTreeMap::new() },
        ]
    }
}

/// An operation and how much of it each index receives
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Step {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(default = "get_true", skip_serializing_if = "is_true")]
    pub enabled: bool,
    pub operation: Operation,
    /// From 0, unchanged, to 1, the operation's full result; indices not
    /// listed are unchanged
    #[serde(default)]
    pub weights: BTreeMap<usize, f32>,
}

impl Step {
    pub fn new(operation: Operation) -> Self {
        Step {
            label: String::new(),
            enabled: true,
            operation,
            weights: BTreeMap::new(),
        }
    }

    pub fn get_weight(&self, index: usize) -> f32 {
        self.weights.get(&index).copied().unwrap_or(0f32).clamp(0f32, 1f32)
    }
}

/// A saved edit: where its colors come from, where they go, and the steps
/// between. Paths are relative to the edit file.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PaletteEdit {
    pub palette: String,
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "write_inner")]
    pub ranges: Option<String>,
    /// Where the result is exported, relative to this file: the palette
    /// image, or the whole PLAYPAL when it ends in `.lmp` or `.wad`
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "write_inner")]
    pub output: Option<String>,
    pub steps: Vec<Step>,
    /// The extra palettes of a PLAYPAL made from the result
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "write_inner")]
    pub effects: Option<Effects>,
}

/// Writes optional settings without `Some(…)`, as they are read
fn write_inner<T: Serialize, S: serde::Serializer>(value: &Option<T>, serializer: S) -> Result<S::Ok, S::Error> {
    match value {
        Some(value) => value.serialize(serializer),
        None => serializer.serialize_none(),
    }
}

impl PaletteEdit {
    /// Reads an edit; optional settings are written with or without
    /// `Some(…)`
    pub fn load(path: &Path) -> Result<Self, String> {
        let source = fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
        ron::Options::default()
            .with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME)
            .from_str(&source)
            .map_err(|error| format!("{}: {error}", path.display()))
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        let config = ron::ser::PrettyConfig::new().struct_names(false);
        let source = ron::ser::to_string_pretty(self, config).map_err(|error| error.to_string())?;
        fs::write(path, source + "\n").map_err(|error| format!("{}: {error}", path.display()))
    }
}

/// Runs enabled steps over the colors in order; also returns problems, such
/// as settings along ranges that do not exist, which leave a step's
/// settings at their start values
pub fn apply_steps(
    colors: &[ConvertibleColor],
    definitions: &[RangeDefinition],
    steps: &[Step],
) -> (Vec<ConvertibleColor>, Vec<String>) {
    let mut colors = colors.to_vec();
    let mut problems = vec![];
    for (position, step) in steps.iter().enumerate().filter(|(_, step)| step.enabled) {
        let mut get_setting = |setting: &Setting| -> Vec<f32> {
            match setting {
                Setting::Constant(value) => vec![*value; colors.len()],
                Setting::Along { range, start, end } => {
                    let found = definitions.iter().find(|definition| definition.name == *range);
                    if found.is_none() {
                        problems.push(format!("step {}: no range named \"{range}\"", position + 1));
                    }
                    get_positions(&colors, found)
                        .iter()
                        .map(|position| start + (end - start) * position)
                        .collect()
                }
            }
        };
        let changed: Vec<ConvertibleColor> = match &step.operation {
            Operation::Lightness { add } => {
                let add = get_setting(add);
                apply_each(&colors, step, |index, color| {
                    let mut result = *color;
                    result.set_perceived_lightness(color.get_perceived_lightness() + add[index]);
                    result
                })
            }
            Operation::Hue { rotate, keep_lightness } => {
                let rotate = get_setting(rotate);
                apply_each(&colors, step, |index, color| {
                    let mut lch: Oklcha = color.inner.into_color();
                    lch.hue += rotate[index];
                    get_fitted(color, lch, *keep_lightness)
                })
            }
            Operation::SetHue { hue, keep_lightness } => {
                let hue = get_setting(hue);
                apply_each(&colors, step, |index, color| {
                    let mut lch: Oklcha = color.inner.into_color();
                    lch.hue = hue[index].into();
                    get_fitted(color, lch, *keep_lightness)
                })
            }
            Operation::Chroma { scale, keep_lightness } => {
                let scale = get_setting(scale);
                apply_each(&colors, step, |index, color| {
                    let mut lch: Oklcha = color.inner.into_color();
                    lch.chroma *= scale[index].max(0f32);
                    get_fitted(color, lch, *keep_lightness)
                })
            }
            Operation::Tint { color: tint, amount, keep_lightness } => {
                let amount = get_setting(amount);
                let tint = get_oklab(*tint);
                apply_each(&colors, step, |index, color| {
                    let mut mixed = color.inner;
                    mixed.color = mixed.color.mix(tint, amount[index].clamp(0f32, 1f32));
                    get_fitted(color, mixed.into_color(), *keep_lightness)
                })
            }
            Operation::Replace { colors: replaced } => apply_each(&colors, step, |index, color| {
                match replaced.get(&index) {
                    Some(rgb) => ConvertibleColor {
                        inner: Oklaba::from_color_unclamped(get_oklab(*rgb)).with_alpha_of(color),
                    },
                    None => *color,
                }
            }),
        };
        colors = changed;
    }
    (colors, problems)
}

trait WithAlphaOf {
    fn with_alpha_of(self, color: &ConvertibleColor) -> Self;
}

impl WithAlphaOf for Oklaba {
    fn with_alpha_of(mut self, color: &ConvertibleColor) -> Self {
        self.alpha = color.inner.alpha;
        self
    }
}

fn get_oklab(rgb: [u8; 3]) -> palette::Oklab {
    Srgb::new(rgb[0], rgb[1], rgb[2]).into_format::<f32>().into_color()
}

/// Applies an operation to every index with a weight, blending its result
/// with the color it started from by the weight
fn apply_each(
    colors: &[ConvertibleColor],
    step: &Step,
    operate: impl Fn(usize, &ConvertibleColor) -> ConvertibleColor,
) -> Vec<ConvertibleColor> {
    colors
        .iter()
        .enumerate()
        .map(|(index, color)| match step.get_weight(index) {
            0f32 => *color,
            1f32 => operate(index, color),
            weight => {
                let result = operate(index, color);
                ConvertibleColor {
                    inner: color.inner.mix(result.inner, weight),
                }
            }
        })
        .collect()
}

/// The color with chroma reduced until it lies in sRGB, keeping Oklch
/// lightness and hue; then given the perceived lightness of `original` when
/// asked
pub(super) fn get_fitted(original: &ConvertibleColor, mut lch: Oklcha, keep_lightness: bool) -> ConvertibleColor {
    let is_inside = |lch: &Oklcha| Srgb::from_color_unclamped(lch.color).is_within_bounds();
    if !is_inside(&lch) {
        let (mut low, mut high) = (0f32, lch.chroma);
        while high - low > 0.0005f32 {
            let middle = (low + high) / 2f32;
            let mut candidate = lch;
            candidate.chroma = middle;
            match is_inside(&candidate) {
                true => low = middle,
                false => high = middle,
            }
        }
        lch.chroma = low;
    }
    let mut result = ConvertibleColor {
        inner: Oklaba::from_color_unclamped(lch),
    };
    if keep_lightness {
        result.set_perceived_lightness(original.get_perceived_lightness());
    }
    result
}

/// Where each index lies along a range's core colors, from 0 at the darkest
/// to 1 at the lightest; core colors are spaced evenly in lightness order and
/// other indices placed by their lightness. No range gives 0 everywhere.
fn get_positions(colors: &[ConvertibleColor], range: Option<&RangeDefinition>) -> Vec<f32> {
    let lightness: Vec<f32> = colors.iter().map(ConvertibleColor::get_perceived_lightness).collect();
    let mut members: Vec<usize> = range
        .map(|range| range.core.clone())
        .unwrap_or_default()
        .into_iter()
        .filter(|index| *index < colors.len())
        .collect();
    members.sort_by(|a, b| lightness[*a].total_cmp(&lightness[*b]).then(a.cmp(b)));
    let mut positions = vec![0f32; colors.len()];
    let (Some(first), Some(last)) = (members.first(), members.last()) else {
        return positions;
    };
    let (darkest, lightest) = (lightness[*first], lightness[*last]);
    for (index, position) in positions.iter_mut().enumerate() {
        *position = match lightest > darkest {
            true => ((lightness[index] - darkest) / (lightest - darkest)).clamp(0f32, 1f32),
            false => 0f32,
        };
    }
    let steps = (members.len() - 1).max(1) as f32;
    for (rank, index) in members.iter().enumerate() {
        positions[*index] = rank as f32 / steps;
    }
    positions
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get_color(rgb: [u8; 3]) -> ConvertibleColor {
        ConvertibleColor {
            inner: Oklaba::from_color_unclamped(get_oklab(rgb)),
        }
    }

    fn get_gray_ramp() -> Vec<ConvertibleColor> {
        [20u8, 80, 140, 200].iter().map(|value| get_color([*value; 3])).collect()
    }

    fn get_definitions() -> Vec<RangeDefinition> {
        vec![RangeDefinition {
            name: "Gray".to_string(),
            core: vec![0, 1, 2],
            // Extensions take no part in the gradient's spacing
            lighter: vec![3],
            ..Default::default()
        }]
    }

    fn get_step(operation: Operation, weights: &[(usize, f32)]) -> Step {
        Step {
            weights: weights.iter().copied().collect(),
            ..Step::new(operation)
        }
    }

    #[test]
    fn unweighted_indices_keep_their_exact_colors() {
        let colors = get_gray_ramp();
        let step = get_step(Operation::Lightness { add: Setting::Constant(10f32) }, &[(1, 1f32)]);
        let (result, problems) = apply_steps(&colors, &[], &[step]);
        assert!(problems.is_empty());
        assert_eq!(result[0].get_rgba8(), colors[0].get_rgba8());
        assert_eq!(result[2].get_rgba8(), colors[2].get_rgba8());
        let raised = result[1].get_perceived_lightness() - colors[1].get_perceived_lightness();
        assert!((raised - 10f32).abs() < 0.5, "raised by {raised}");
    }

    #[test]
    fn disabled_steps_do_nothing() {
        let colors = get_gray_ramp();
        let mut step = get_step(Operation::Lightness { add: Setting::Constant(10f32) }, &[(1, 1f32)]);
        step.enabled = false;
        let (result, _) = apply_steps(&colors, &[], &[step]);
        assert_eq!(result[1].get_rgba8(), colors[1].get_rgba8());
    }

    #[test]
    fn settings_along_a_range_go_from_start_to_end() {
        let colors = get_gray_ramp();
        let positions = get_positions(&colors, Some(&get_definitions()[0]));
        assert_eq!(positions, [0f32, 0.5, 1f32, 1f32]);
        let add = Setting::Along { range: "Gray".to_string(), start: 0f32, end: 10f32 };
        let step = get_step(Operation::Lightness { add }, &[(0, 1f32), (1, 1f32), (2, 1f32)]);
        let (result, problems) = apply_steps(&colors, &get_definitions(), &[step]);
        assert!(problems.is_empty());
        let raised: Vec<f32> = (0..3)
            .map(|index| result[index].get_perceived_lightness() - colors[index].get_perceived_lightness())
            .collect();
        assert!(raised[0].abs() < 0.5 && (raised[1] - 5f32).abs() < 0.5 && (raised[2] - 10f32).abs() < 0.5, "{raised:?}");
    }

    #[test]
    fn missing_ranges_are_reported() {
        let add = Setting::Along { range: "Nothing".to_string(), start: 0f32, end: 10f32 };
        let step = get_step(Operation::Lightness { add }, &[(0, 1f32)]);
        let (_, problems) = apply_steps(&get_gray_ramp(), &get_definitions(), &[step]);
        assert_eq!(problems, ["step 1: no range named \"Nothing\""]);
    }

    #[test]
    fn weights_blend_with_the_input() {
        let colors = vec![get_color([0, 0, 0])];
        let replace = Operation::Replace { colors: BTreeMap::from([(0, [255, 255, 255])]) };
        let (half, _) = apply_steps(&colors, &[], &[get_step(replace.clone(), &[(0, 0.5)])]);
        let (full, _) = apply_steps(&colors, &[], &[get_step(replace, &[(0, 1f32)])]);
        assert_eq!(full[0].get_rgba8(), [255, 255, 255, 255]);
        let lightness: Oklaba = half[0].inner;
        assert!((lightness.l - 0.5).abs() < 0.01);
    }

    #[test]
    fn tint_keeps_perceived_lightness() {
        let colors = vec![get_color([120, 60, 40])];
        let tint = Operation::Tint { color: [0, 80, 255], amount: Setting::Constant(0.5), keep_lightness: true };
        let (result, _) = apply_steps(&colors, &[], &[get_step(tint, &[(0, 1f32)])]);
        let difference = result[0].get_perceived_lightness() - colors[0].get_perceived_lightness();
        assert!(difference.abs() < 0.5, "{difference}");
        assert_ne!(result[0].get_rgba8(), colors[0].get_rgba8());
    }

    #[test]
    fn set_hue_turns_the_way_the_numbers_go() {
        let colors: Vec<ConvertibleColor> =
            [[110, 40, 40], [160, 70, 60], [210, 110, 100], [240, 200, 200]].iter().map(|rgb| get_color(*rgb)).collect();
        let get_middle_hue = |start: f32, end: f32| {
            let hue = Setting::Along { range: "Gray".to_string(), start, end };
            let step = get_step(Operation::SetHue { hue, keep_lightness: false }, &[(1, 1f32)]);
            let (result, problems) = apply_steps(&colors, &get_definitions(), &[step]);
            assert!(problems.is_empty());
            let lch: Oklcha = result[1].inner.into_color();
            lch.hue.into_positive_degrees()
        };
        // Halfway from 350 to 370 is 360, red; from 350 to 10, 180
        let through_red = get_middle_hue(350f32, 370f32);
        assert!(through_red < 2f32 || through_red > 358f32, "{through_red}");
        assert!((get_middle_hue(350f32, 10f32) - 180f32).abs() < 2f32);
        // Grays have no hue to set
        let gray = vec![get_color([128, 128, 128])];
        let step = get_step(Operation::SetHue { hue: Setting::Constant(250f32), keep_lightness: true }, &[(0, 1f32)]);
        let (result, _) = apply_steps(&gray, &[], &[step]);
        assert_eq!(result[0].get_rgba8(), [128, 128, 128, 255]);
    }

    #[test]
    fn chroma_stays_inside_srgb() {
        let colors = vec![get_color([200, 40, 40])];
        let chroma = Operation::Chroma { scale: Setting::Constant(4f32), keep_lightness: false };
        let (result, _) = apply_steps(&colors, &[], &[get_step(chroma, &[(0, 1f32)])]);
        let srgb: Srgb = Srgb::from_color_unclamped(result[0].inner.color);
        assert!(srgb.is_within_bounds());
    }

    #[test]
    fn edits_read_back_unchanged() {
        let edit = PaletteEdit {
            palette: "doom.png".to_string(),
            ranges: Some("doom.ranges".to_string()),
            output: None,
            steps: Operation::create_all()
                .into_iter()
                .map(|operation| get_step(operation, &[(3, 0.25), (4, 1f32)]))
                .collect(),
            effects: None,
        };
        let path = std::env::temp_dir().join(format!("palettecore-edit-{}.ron", std::process::id()));
        edit.save(&path).unwrap();
        let loaded = PaletteEdit::load(&path);
        fs::remove_file(&path).unwrap();
        assert_eq!(loaded.unwrap(), edit);
    }

    #[test]
    fn older_edits_with_some_are_read() {
        let source = "(palette: \"a.png\", ranges: Some(\"a.ranges\"), output: Some(\"b.png\"), steps: [])";
        let path = std::env::temp_dir().join(format!("palettecore-old-edit-{}.ron", std::process::id()));
        fs::write(&path, source).unwrap();
        let loaded = PaletteEdit::load(&path);
        fs::remove_file(&path).unwrap();
        assert_eq!(loaded.unwrap().output.as_deref(), Some("b.png"));
    }

    #[test]
    fn effects_read_back_unchanged() {
        let mut effects = Effects::new(PlaypalLayout::Hexen);
        let settings = effects.settings.entry(Effect::Poison).or_default();
        settings.default = Some(vec![EffectOperation {
            first: End::Mix { color: [1, 2, 3], amount: 0.25 },
            last: End::Derived,
            ..EffectOperation::new(OperationKind::Mix)
        }]);
        let hue = EffectOperation {
            curve: EffectCurve::Gamma { exponent: 2f32 },
            interpolation: Interpolation::Oklch { hue: HuePath::Longer },
            ..EffectOperation::new(OperationKind::Hue)
        };
        settings.ranges.insert("Green".to_string(), vec![hue, EffectOperation::new(OperationKind::Chroma)]);
        settings.ranges.insert("Lights".to_string(), vec![]);
        let edit = PaletteEdit {
            palette: "hexen.png".to_string(),
            ranges: Some("hexen.ranges".to_string()),
            output: Some("playpal.wad".to_string()),
            steps: vec![],
            effects: Some(effects),
        };
        let path = std::env::temp_dir().join(format!("palettecore-effects-{}.ron", std::process::id()));
        edit.save(&path).unwrap();
        let source = fs::read_to_string(&path).unwrap();
        let loaded = PaletteEdit::load(&path);
        fs::remove_file(&path).unwrap();
        assert!(!source.contains("Some("), "{source}");
        assert_eq!(loaded.unwrap(), edit);
    }
}
