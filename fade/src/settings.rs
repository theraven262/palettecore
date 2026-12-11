//! Fade settings: how each range of a palette fades in a colormap, kept
//! apart from the range definitions so that the same ranges can fade in
//! several ways.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use indexmap::IndexMap;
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

/// Settings of one range, or the defaults of every range; a setting left
/// out comes from the defaults, and from the built-in value when the
/// defaults leave it out too
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RangeFade {
    /// Built in: Linear
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub falloff: Option<Falloff>,
    /// In any order; a range's own list replaces the default list as a
    /// whole. Built in: none, every darkened color comes from the range
    /// itself
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stops: Option<Vec<Stop>>,
    /// The range that the inverted colors of the invulnerability row are
    /// taken from. Built in: the range itself
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invuln_range: Option<String>,
}

/// The contents of a `.fade` file
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FadeSettings {
    #[serde(default)]
    pub default: RangeFade,
    /// Settings of single ranges, by range name, overriding the defaults
    #[serde(default)]
    pub ranges: IndexMap<String, RangeFade>,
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
    /// Lowest first
    pub stops: Vec<(f32, ResolvedTarget)>,
    pub invuln_range: RangeId,
}

impl ResolvedFade {
    /// The target of the lowest stop above `lightness`, if any
    pub fn get_stop_target(&self, lightness: f32) -> Option<ResolvedTarget> {
        self.stops
            .iter()
            .find(|(at, _)| lightness < *at)
            .map(|(_, target)| *target)
    }
}

impl FadeSettings {
    pub fn load(path: &Path) -> Result<Self, String> {
        let source = fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
        FadeSettings::read(&source).map_err(|error| format!("{}: {error}", path.display()))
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
        Checked {
            falloff: fade.falloff,
            stops,
            invuln_range,
        }
    }
}
