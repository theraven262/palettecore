//! Fade settings: how each range of a palette fades in a colormap, kept
//! apart from the range definitions so that the same ranges can fade in
//! several ways.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use indexmap::IndexMap;
use palettecore::color::OklchColor;
use palettecore::color_palette::{Palette, PaletteIndex, PaletteRangeName, RangeId};
use serde::{Deserialize, Serialize};

/// How the darkening grows over the fade rows, from none in the first row
/// towards full darkness
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Falloff {
    /// Never darkens: the colors stay as bright as they are in every row
    Fullbright,
    /// Darkens lightness evenly from row to row
    Linear,
    /// Darkens lightness by the row's position raised to `exponent`
    Gamma { exponent: f32 },
    /// Dims light rather than lightness; exponent 1.0 matches vanilla Doom,
    /// lower values keep the far rows brighter (0.45 is physical dimming)
    Light { exponent: f32 },
}

impl Falloff {
    /// How much the colors of fade row `row` (0 to 31) are darkened, from
    /// 0 (unchanged) to 1 (black)
    pub fn get_amount(&self, row: usize) -> f32 {
        match self {
            Falloff::Fullbright => 0f32,
            Falloff::Linear => row as f32 / 31f32,
            Falloff::Gamma { exponent } => (row as f32 / 31f32).powf(*exponent),
            Falloff::Light { exponent } => 1f32 - (1f32 - row as f32 / 32f32).powf(*exponent),
        }
    }
}

/// Where a darkened color below a stop is taken from
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum StopTarget {
    /// The member of the named range nearest to the darkened lightness
    Range(String),
    /// Always this palette index
    Index(usize),
}

/// A darkened color with a perceived lightness below `at` (0 to 100) is
/// taken from `to`, unless a lower stop is below it too
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Stop {
    pub at: f32,
    pub to: StopTarget,
}

/// How the fog thickens between its start and end rows, from 0 to 1
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum FogCurve {
    Linear,
    /// The position between start and end raised to `exponent`: below 1
    /// thickens quickly at first, above 1 slowly
    Gamma { exponent: f32 },
}

impl FogCurve {
    /// The share of the fog color at `position` (0 at the start row, 1 at
    /// the end row)
    pub fn get_amount(&self, position: f32) -> f32 {
        let position = position.clamp(0f32, 1f32);
        match self {
            FogCurve::Linear => position,
            FogCurve::Gamma { exponent } => position.powf(*exponent),
        }
    }
}

/// Fog: from row `start` on, the colormap's colors mix towards `color`
/// until they reach it at row `end`, each then the nearest color of the
/// whole palette
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum FogSetting {
    /// No fog, as for colors of lights that shine through it
    Off,
    Fog {
        color: OklchColor,
        start: usize,
        end: usize,
        curve: FogCurve,
    },
}

/// Settings of one range, or the defaults of every range; a setting left
/// out comes from the defaults, and from the built-in value when the
/// defaults leave it out too
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RangeFade {
    /// Built in: Linear
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "write_inner")]
    pub falloff: Option<Falloff>,
    /// In any order; a range's own list replaces the default list as a
    /// whole. Built in: none, every darkened color comes from the range
    /// itself
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "write_inner")]
    pub stops: Option<Vec<Stop>>,
    /// The range that the inverted colors of the invulnerability row are
    /// taken from. Built in: the range itself
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "write_inner")]
    pub invuln_range: Option<String>,
    /// Applies only to the fog map (`fog_output`). Built in: Off
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "write_inner")]
    pub fog: Option<FogSetting>,
}

/// The contents of a `.fade` file. Paths are relative to the file
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FadeSettings {
    /// The palette image
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "write_inner")]
    pub palette: Option<String>,
    /// The palette's range definitions
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "write_inner")]
    pub definitions: Option<String>,
    /// Where the colormap is written
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "write_inner")]
    pub output: Option<String>,
    /// Where the colormap with fog is written, as Hexen's FOGMAP
    #[serde(default, skip_serializing_if = "Option::is_none", serialize_with = "write_inner")]
    pub fog_output: Option<String>,
    #[serde(default, skip_serializing_if = "RangeFade::is_empty")]
    pub default: RangeFade,
    /// Settings of single ranges, by range name, overriding the defaults
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub ranges: IndexMap<String, RangeFade>,
}

/// Writes a present optional value as the value itself, as `read` takes
/// it; absent ones are skipped
fn write_inner<T: Serialize, S: serde::Serializer>(value: &Option<T>, serializer: S) -> Result<S::Ok, S::Error> {
    match value {
        Some(value) => value.serialize(serializer),
        None => serializer.serialize_none(),
    }
}

impl RangeFade {
    /// Whether it sets nothing
    pub fn is_empty(&self) -> bool {
        *self == RangeFade::default()
    }
}

/// A stop's target checked against a palette
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ResolvedTarget {
    Range(RangeId),
    Index(PaletteIndex),
}

/// Every setting of one range, with names and indices checked against a
/// palette
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedFade {
    pub falloff: Falloff,
    /// None where the range has no fog
    pub fog: Option<ResolvedFog>,
    /// Lowest first
    pub stops: Vec<(f32, ResolvedTarget)>,
    pub invuln_range: RangeId,
}

/// The fog of one range
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedFog {
    pub color: OklchColor,
    pub start: usize,
    pub end: usize,
    pub curve: FogCurve,
}

impl ResolvedFog {
    /// The share of the fog color in `row`: none before the start row, all
    /// from the end row on
    pub fn get_amount(&self, row: usize) -> f32 {
        match (row < self.start, row >= self.end) {
            (true, _) => 0f32,
            (false, true) => 1f32,
            (false, false) => self
                .curve
                .get_amount((row - self.start) as f32 / (self.end - self.start) as f32),
        }
    }
}

impl ResolvedFade {
    /// The lowest stop above `lightness` and its target, if any
    pub fn get_stop(&self, lightness: f32) -> Option<(f32, ResolvedTarget)> {
        self.stops.iter().find(|(at, _)| lightness < *at).copied()
    }
}

impl FadeSettings {
    pub fn load(path: &Path) -> Result<Self, String> {
        let source = fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
        FadeSettings::read(&source).map_err(|error| format!("{}: {error}", path.display()))
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        fs::write(path, self.create_source()?).map_err(|error| format!("{}: {error}", path.display()))
    }

    /// The text of a `.fade` file, which `read` reads back
    pub fn create_source(&self) -> Result<String, String> {
        let config = ron::ser::PrettyConfig::new().struct_names(false);
        ron::ser::to_string_pretty(self, config)
            .map(|source| source + "\n")
            .map_err(|error| error.to_string())
    }

    /// Reads the text of a `.fade` file; optional settings are written
    /// without `Some(…)`
    pub fn read(source: &str) -> Result<Self, String> {
        ron::Options::default()
            .with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME)
            .from_str(source)
            .map_err(|error| error.to_string())
    }

    /// The settings of every range of `palette`, or every problem found:
    /// names that are not ranges of the palette, indices outside it, stops
    /// at the same lightness and exponents that are not above 0
    pub fn resolve(&self, palette: &Palette) -> Result<HashMap<RangeId, ResolvedFade>, Vec<String>> {
        let range_set = palette.get_range_set();
        let mut problems = vec![];
        let default = Checked::create(&self.default, "default", palette, &mut problems);
        let mut overrides = HashMap::new();
        for (name, fade) in &self.ranges {
            let place = format!("range \"{name}\"");
            match range_set.get_range_id(&PaletteRangeName::from(name.as_str())) {
                Ok(range) => {
                    overrides.insert(range, Checked::create(fade, &place, palette, &mut problems));
                }
                Err(_) => problems.push(format!("ranges: no range named \"{name}\"")),
            }
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        let fades = range_set
            .get_range_ids()
            .map(|range| {
                let own = overrides.get(&range);
                let fade = ResolvedFade {
                    falloff: own
                        .and_then(|fade| fade.falloff)
                        .or(default.falloff)
                        .unwrap_or(Falloff::Linear),
                    stops: own
                        .and_then(|fade| fade.stops.clone())
                        .or(default.stops.clone())
                        .unwrap_or_default(),
                    invuln_range: own
                        .and_then(|fade| fade.invuln_range)
                        .or(default.invuln_range)
                        .unwrap_or(range),
                    fog: match own.and_then(|fade| fade.fog).or(default.fog) {
                        Some(FogSetting::Fog { color, start, end, curve }) => Some(ResolvedFog {
                            color,
                            start,
                            end,
                            curve,
                        }),
                        Some(FogSetting::Off) | None => None,
                    },
                };
                (range, fade)
            })
            .collect();
        Ok(fades)
    }
}

/// One `RangeFade` with its names and indices checked
struct Checked {
    falloff: Option<Falloff>,
    fog: Option<FogSetting>,
    stops: Option<Vec<(f32, ResolvedTarget)>>,
    invuln_range: Option<RangeId>,
}

impl Checked {
    fn create(fade: &RangeFade, place: &str, palette: &Palette, problems: &mut Vec<String>) -> Self {
        let find = |name: &str, field: &str, problems: &mut Vec<String>| {
            let found = palette.get_range_set().get_range_id(&PaletteRangeName::from(name)).ok();
            if found.is_none() {
                problems.push(format!("{place}: {field}: no range named \"{name}\""));
            }
            found
        };
        let invuln_range = fade
            .invuln_range
            .as_ref()
            .and_then(|name| find(name, "invuln_range", problems));
        let stops = fade.stops.as_ref().map(|stops| {
            let mut resolved: Vec<(f32, ResolvedTarget)> = stops
                .iter()
                .filter_map(|stop| {
                    let target = match &stop.to {
                        StopTarget::Range(name) => {
                            ResolvedTarget::Range(find(name, &format!("stop at {}", stop.at), problems)?)
                        }
                        StopTarget::Index(index) if *index < palette.len() => {
                            ResolvedTarget::Index(PaletteIndex::from(*index))
                        }
                        StopTarget::Index(index) => {
                            problems.push(format!(
                                "{place}: stop at {}: index {index} is outside the palette's {} colors",
                                stop.at,
                                palette.len()
                            ));
                            return None;
                        }
                    };
                    Some((stop.at, target))
                })
                .collect();
            resolved.sort_by(|a, b| a.0.total_cmp(&b.0));
            resolved
        });
        if let Some(stops) = &fade.stops {
            let mut ats: Vec<f32> = stops.iter().map(|stop| stop.at).collect();
            ats.sort_by(f32::total_cmp);
            ats.windows(2)
                .filter(|pair| pair[0] == pair[1])
                .for_each(|pair| problems.push(format!("{place}: two stops at {}", pair[0])));
            ats.iter()
                .filter(|at| !at.is_finite())
                .for_each(|at| problems.push(format!("{place}: stop at {at} is not a number")));
        }
        if let Some(Falloff::Gamma { exponent } | Falloff::Light { exponent }) = fade.falloff
            && exponent <= 0f32
        {
            problems.push(format!("{place}: falloff exponent {exponent} is not above 0"));
        }
        if let Some(FogSetting::Fog { color, start, end, curve }) = fade.fog {
            if end >= crate::colormap::FADE_ROWS || start > end {
                problems.push(format!(
                    "{place}: fog from row {start} to row {end}: rows go from 0 to {}, start no later than end",
                    crate::colormap::FADE_ROWS - 1
                ));
            }
            if !(0f32..=1f32).contains(&color.l) || color.c < 0f32 || !color.h.is_finite() {
                problems.push(format!(
                    "{place}: fog color needs l from 0 to 1, c of 0 or more and a hue, not {color:?}"
                ));
            }
            if let FogCurve::Gamma { exponent } = curve
                && exponent <= 0f32
            {
                problems.push(format!("{place}: fog curve exponent {exponent} is not above 0"));
            }
        }
        Checked {
            falloff: fade.falloff,
            fog: fade.fog,
            stops,
            invuln_range,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_settings_read_back_unchanged() {
        let settings = FadeSettings::read(
            r#"(
                palette: "../palettes/doom.png",
                definitions: "doom.ranges",
                default: (falloff: Light(exponent: 0.45), invuln_range: "Grayscale"),
                fog_output: "fogmap.png",
                ranges: {
                    "Red": (stops: [(at: 35, to: Range("DullRed")), (at: 5, to: Index(0))]),
                    "Blue": (falloff: Fullbright, fog: Off),
                    "Gold": (fog: Fog(color: (l: 0.7, c: 0.05, h: 90), start: 4, end: 28, curve: Gamma(exponent: 0.5))),
                },
            )"#,
        )
        .unwrap();
        let source = settings.create_source().unwrap();
        assert!(!source.contains("Some("), "{source}");
        assert!(source.contains(r#"palette: "../palettes/doom.png""#), "{source}");
        assert!(!source.contains("\n    output:"), "{source}");
        assert_eq!(FadeSettings::read(&source).unwrap(), settings);
        assert_eq!(FadeSettings::default().create_source().unwrap(), "()\n");
    }

    #[test]
    fn shipped_settings_are_read() {
        for name in ["doom", "heretic", "hexen", "hexen2", "strife"] {
            let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("settings/{name}.fade"));
            let settings = FadeSettings::load(&path).unwrap();
            assert_eq!(settings.default.invuln_range.as_deref(), Some("Grayscale"), "{name}");
        }
    }
}
