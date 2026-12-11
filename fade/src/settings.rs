//! Fade settings: how each range of a palette fades in a colormap, kept
//! apart from the range definitions so that the same ranges can fade in
//! several ways.

use std::collections::HashMap;
use std::fs;
use std::path::Path;

use indexmap::IndexMap;
use palettecore::color_palette::{Palette, PaletteRangeName, RangeId};
use serde::{Deserialize, Serialize};

/// How the darkening grows over the fade rows, from none in the first row
/// towards full darkness
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Falloff {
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
            Falloff::Linear => row as f32 / 31f32,
            Falloff::Gamma { exponent } => (row as f32 / 31f32).powf(*exponent),
            Falloff::Light { exponent } => 1f32 - (1f32 - row as f32 / 32f32).powf(*exponent),
        }
    }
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
    /// The range that darkened colors below `dark_level` are taken from.
    /// Built in: the range itself
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dark_range: Option<String>,
    /// Perceived lightness (0 to 100) below which a darkened color is
    /// taken from the dark range. Built in: 0, never
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dark_level: Option<f32>,
    /// Perceived lightness (0 to 100) below which a darkened color becomes
    /// palette index 0. Built in: 0, never
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub black_level: Option<f32>,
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

/// Every setting of one range, with range names checked against a palette
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResolvedFade {
    pub falloff: Falloff,
    pub dark_range: RangeId,
    pub dark_level: f32,
    pub black_level: f32,
    pub invuln_range: RangeId,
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
    /// names that are not ranges of the palette and exponents that are not
    /// above 0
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
                let get = |get: fn(&Checked) -> Option<RangeId>| own.and_then(get).or(get(&default)).unwrap_or(range);
                let get_level = |get: fn(&Checked) -> Option<f32>| own.and_then(get).or(get(&default)).unwrap_or(0f32);
                let fade = ResolvedFade {
                    falloff: own
                        .and_then(|fade| fade.falloff)
                        .or(default.falloff)
                        .unwrap_or(Falloff::Linear),
                    dark_range: get(|fade| fade.dark_range),
                    dark_level: get_level(|fade| fade.dark_level),
                    black_level: get_level(|fade| fade.black_level),
                    invuln_range: get(|fade| fade.invuln_range),
                };
                (range, fade)
            })
            .collect();
        Ok(fades)
    }
}

/// One `RangeFade` with its range names looked up
struct Checked {
    falloff: Option<Falloff>,
    dark_range: Option<RangeId>,
    dark_level: Option<f32>,
    black_level: Option<f32>,
    invuln_range: Option<RangeId>,
}

impl Checked {
    fn create(fade: &RangeFade, place: &str, palette: &Palette, problems: &mut Vec<String>) -> Self {
        let mut find = |name: &Option<String>, field: &str| {
            let name = name.as_ref()?;
            let found = palette.get_range_set().get_range_id(&PaletteRangeName::from(name.as_str())).ok();
            if found.is_none() {
                problems.push(format!("{place}: {field}: no range named \"{name}\""));
            }
            found
        };
        let dark_range = find(&fade.dark_range, "dark_range");
        let invuln_range = find(&fade.invuln_range, "invuln_range");
        if let Some(Falloff::Gamma { exponent } | Falloff::Light { exponent }) = fade.falloff
            && exponent <= 0f32
        {
            problems.push(format!("{place}: falloff exponent {exponent} is not above 0"));
        }
        Checked {
            falloff: fade.falloff,
            dark_range,
            dark_level: fade.dark_level,
            black_level: fade.black_level,
            invuln_range,
        }
    }
}
