use std::collections::HashMap;
use std::fs;
use std::path::Path;

use serde::Deserialize;

use super::{Palette, PaletteIndex, RangeId, RangeSet, SourceTransform};
use crate::error::{MappingError, PaletteError};
use crate::indexed_image::{IndexedImage, Pixel};
use crate::placement::Placement;

/// A mapping file: transforms of the source palette's lightness, and
/// (source, target) range name pairs. Older files hold the pairs alone,
/// which is no transforms
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StoredMapping {
    pub transforms: Vec<SourceTransform>,
    pub pairs: Vec<(String, String)>,
}

#[derive(Deserialize)]
struct FullMapping {
    #[serde(default)]
    transforms: Vec<SourceTransform>,
    pairs: Vec<(String, String)>,
}

impl StoredMapping {
    pub fn load(path: &Path) -> Result<Self, PaletteError> {
        let text = fs::read_to_string(path).map_err(|error| MappingError::ReadError {
            inner: format!("{}: {error}", path.display()),
        })?;
        StoredMapping::parse(&text).map_err(|error| {
            MappingError::ReadError {
                inner: format!("{}: {error}", path.display()),
            }
            .into()
        })
    }

    fn parse(text: &str) -> Result<Self, ron::error::SpannedError> {
        match ron::from_str::<Vec<(String, String)>>(text) {
            Ok(pairs) => Ok(StoredMapping { transforms: vec![], pairs }),
            // A list that does not read is reported as a list
            Err(error) if text.trim_start().starts_with('[') => Err(error),
            Err(_) => ron::from_str::<FullMapping>(text).map(|full| StoredMapping {
                transforms: full.transforms,
                pairs: full.pairs,
            }),
        }
    }

    /// The file's text: always with transforms, which may be none, and
    /// one pair per line as older files have them
    pub fn create_source(&self) -> String {
        let mut source = String::from("(\n    transforms: [\n");
        for transform in &self.transforms {
            let line = match transform {
                SourceTransform::Multiply { factor } => format!("Multiply(factor: {factor:?})"),
                SourceTransform::Contrast { amount, pivot: None } => format!("Contrast(amount: {amount:?})"),
                SourceTransform::Contrast {
                    amount,
                    pivot: Some(pivot),
                } => format!("Contrast(amount: {amount:?}, pivot: Some({pivot:?}))"),
            };
            source += &format!("        {line},\n");
        }
        source += "    ],\n    pairs: [\n";
        for (from, to) in &self.pairs {
            source += &format!("        ({from:?}, {to:?}),\n");
        }
        source + "    ],\n)\n"
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        fs::write(path, self.create_source())
    }
}

/// Source range to target range assignments, resolved against the ranges
/// of both palettes when loaded
#[derive(Debug, Clone)]
pub struct PaletteMapping {
    /// Target of each source range; None leaves the range untouched
    targets: Vec<Option<RangeId>>,
}

impl PaletteMapping {
    /// Mapping between two palettes; every source range must be mapped
    pub fn load_between(
        path: &Path,
        source: &RangeSet,
        target: &RangeSet,
    ) -> Result<Self, PaletteError> {
        let pairs = PaletteMapping::read_pairs(path)?;
        PaletteMapping::create(&pairs, source, target, true, &path.display().to_string())
    }

    /// Mapping within one palette; unmapped ranges are left untouched
    pub fn load_within(path: &Path, ranges: &RangeSet) -> Result<Self, PaletteError> {
        let pairs = PaletteMapping::read_pairs(path)?;
        PaletteMapping::create(&pairs, ranges, ranges, false, &path.display().to_string())
    }

    /// Mapping between two palettes from (source, target) range name pairs;
    /// every source range must be mapped
    pub fn create_between(
        pairs: &[(String, String)],
        source: &RangeSet,
        target: &RangeSet,
    ) -> Result<Self, PaletteError> {
        PaletteMapping::create(pairs, source, target, true, "")
    }

    /// Mapping within one palette from (source, target) range name pairs;
    /// unmapped ranges are left untouched
    pub fn create_within(pairs: &[(String, String)], ranges: &RangeSet) -> Result<Self, PaletteError> {
        PaletteMapping::create(pairs, ranges, ranges, false, "")
    }

    /// The (source, target) range name pairs of a .map file, unchecked;
    /// transforms the file holds are left out
    pub fn read_pairs(path: &Path) -> Result<Vec<(String, String)>, PaletteError> {
        Ok(StoredMapping::load(path)?.pairs)
    }

    /// Mapping between two palettes from (source, target) range name
    /// pairs, leaving out pairs that cannot be resolved and unmapped
    /// source ranges; also returns the problems, as `create_between` would
    pub fn create_lenient(
        pairs: &[(String, String)],
        source: &RangeSet,
        target: &RangeSet,
    ) -> (Self, Vec<String>) {
        PaletteMapping::resolve(pairs, source, target, true)
    }

    /// `origin` names the mapping in problems: its path, or empty
    fn create(
        pairs: &[(String, String)],
        source: &RangeSet,
        target: &RangeSet,
        require_complete: bool,
        origin: &str,
    ) -> Result<Self, PaletteError> {
        let (mapping, problems) = PaletteMapping::resolve(pairs, source, target, require_complete);
        if !problems.is_empty() {
            return Err(MappingError::InvalidMapping {
                path: origin.to_string(),
                problems,
            }
            .into());
        }
        Ok(mapping)
    }

    /// The pairs that resolve, and the problems with the others
    fn resolve(
        pairs: &[(String, String)],
        source: &RangeSet,
        target: &RangeSet,
        require_complete: bool,
    ) -> (Self, Vec<String>) {
        let mut problems = vec![];
        let mut assigned: HashMap<RangeId, &str> = HashMap::new();
        let mut targets = vec![None; source.get_range_count()];
        for (source_name, target_name) in pairs {
            let source_range = source.get_range_id(&source_name.as_str().into());
            let target_range = target.get_range_id(&target_name.as_str().into());
            if source_range.is_err() {
                problems.push(format!("source range \"{source_name}\" does not exist"));
            }
            if target_range.is_err() {
                problems.push(format!("target range \"{target_name}\" does not exist"));
            }
            let (Ok(source_range), Ok(target_range)) = (source_range, target_range) else {
                continue;
            };
            match assigned.insert(source_range, target_name) {
                Some(previous) if previous != target_name => problems.push(format!(
                    "source range \"{source_name}\" is mapped to both \"{previous}\" and \"{target_name}\""
                )),
                _ => targets[source_range.get_position()] = Some(target_range),
            }
        }
        if require_complete {
            source
                .get_range_ids()
                .filter(|range| targets[range.get_position()].is_none())
                .for_each(|range| {
                    problems.push(format!(
                        "source range \"{}\" is not mapped",
                        source.get_range_name(range)
                    ))
                });
        }
        (PaletteMapping { targets }, problems)
    }

    pub fn get_target_range(&self, source: RangeId) -> Option<RangeId> {
        self.targets.get(source.get_position()).copied().flatten()
    }
}

impl Palette {
    /// Replaces each color with the color of its mapped target range in
    /// `target_palette` nearest in perceived lightness
    pub fn transform_into(
        self,
        mapping: &PaletteMapping,
        target_palette: &Palette,
    ) -> Result<Self, PaletteError> {
        let colors = self
            .get_mapped_indices(mapping, target_palette)
            .into_iter()
            .enumerate()
            .map(|(position, index)| {
                let index = index.ok_or_else(|| MappingError::Unmapped {
                    name: self
                        .ranges
                        .get_range_name(self.ranges.get_core_range(PaletteIndex::from(position)))
                        .clone(),
                })?;
                Ok(target_palette.colors[index.get_position()])
            })
            .collect::<Result<Vec<_>, PaletteError>>()?;
        Ok(self.replace_colors(colors))
    }

    /// The color of `target_palette` each color maps to: the member of
    /// its range's target range nearest in perceived lightness, or None
    /// where its range is not mapped
    pub fn get_mapped_indices(
        &self,
        mapping: &PaletteMapping,
        target_palette: &Palette,
    ) -> Vec<Option<PaletteIndex>> {
        (0..self.len())
            .map(|position| {
                let source_range = self.ranges.get_core_range(PaletteIndex::from(position));
                mapping
                    .get_target_range(source_range)
                    .map(|range| target_palette.quantise_in_range(range, self.lightness[position]))
            })
            .collect()
    }

    /// Moves pixels of each mapped range into its target range, quantising
    /// their real lightness there; unmapped pixels are left untouched
    /// Moves every pixel into the range of the pixel of `guide` placed over
    /// it, re-quantised from its real lightness. Pixels the guide doesn't
    /// cover, or covers with a fully transparent pixel, are unchanged
    pub fn remap_image_by(
        &self,
        image: &IndexedImage,
        guide: &IndexedImage,
        placement: Placement,
    ) -> IndexedImage {
        let pixels = image
            .pixels
            .iter()
            .enumerate()
            .map(|(position, pixel)| {
                let (x, y) = (position % image.width, position / image.width);
                match placement.locate(x, y, guide.width, guide.height) {
                    Some(source) if guide.pixels[source].alpha > 0f32 => {
                        let range = guide.pixels[source].range;
                        Pixel {
                            index: self.quantise_in_range(range, pixel.real_lightness),
                            range,
                            ..*pixel
                        }
                    }
                    _ => *pixel,
                }
            })
            .collect();
        IndexedImage::create_from_pixels(image.width, image.height, pixels)
    }

    pub fn remap_image(&self, image: &IndexedImage, mapping: &PaletteMapping) -> IndexedImage {
        let pixels = image
            .pixels
            .iter()
            .map(|pixel| match mapping.get_target_range(pixel.range) {
                Some(range) => Pixel {
                    index: self.quantise_in_range(range, pixel.real_lightness),
                    range,
                    ..*pixel
                },
                None => *pixel,
            })
            .collect();
        IndexedImage::create_from_pixels(image.width, image.height, pixels)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::{ConvertibleColor, PaletteColor};
    use crate::color_palette::RangeDefinition;

    /// Grays and reds, each a range: `(name, colors)`
    fn create_palette(ranges: &[(&str, &[[u8; 3]])]) -> Palette {
        let mut colors = vec![];
        let mut definitions = vec![];
        for (name, members) in ranges {
            let start = colors.len();
            colors.extend(members.iter().map(|[red, green, blue]| {
                PaletteColor::from(ConvertibleColor::from_rgba8([*red, *green, *blue, 255]))
            }));
            definitions.push(RangeDefinition {
                name: name.to_string(),
                core: (start..colors.len()).collect(),
                ..Default::default()
            });
        }
        let ranges = RangeSet::create_from_definitions(&definitions, colors.len()).unwrap();
        let len = colors.len() as u32;
        Palette::create_from_colors(colors, ranges, len, 1)
    }

    fn create_grays() -> Palette {
        create_palette(&[
            ("Gray", &[[20, 20, 20], [70, 70, 70], [120, 120, 120], [170, 170, 170], [220, 220, 220]]),
            ("Red", &[[90, 10, 10], [160, 30, 30], [230, 60, 60]]),
        ])
    }

    #[test]
    fn pair_lists_read_without_transforms() {
        let stored = StoredMapping::parse("[\n    (\"A\", \"B\"),\n    (\"C\", \"D\"),\n]\n").unwrap();
        assert!(stored.transforms.is_empty());
        assert_eq!(stored.pairs, vec![("A".into(), "B".into()), ("C".into(), "D".into())]);
        assert!(StoredMapping::parse("[(\"A\")]").is_err());
    }

    #[test]
    fn saved_mappings_read_back_unchanged() {
        let stored = StoredMapping {
            transforms: vec![
                SourceTransform::Multiply { factor: 1f32 + 0.175 },
                SourceTransform::Contrast { amount: -0.2, pivot: None },
                SourceTransform::Contrast { amount: 0.3, pivot: Some(42.5) },
            ],
            pairs: vec![("Gray \"light\"".into(), "Grayscale".into()), ("Red".into(), "Red".into())],
        };
        let source = stored.create_source();
        assert_eq!(StoredMapping::parse(&source).unwrap(), stored);
        // Factors survive bit for bit, so saved files map as the CLI does
        let SourceTransform::Multiply { factor } = StoredMapping::parse(&source).unwrap().transforms[0] else {
            panic!("not a multiply");
        };
        assert_eq!(factor.to_bits(), (1f32 + 0.175).to_bits());
        let empty = StoredMapping::default();
        assert_eq!(StoredMapping::parse(&empty.create_source()).unwrap(), empty);
    }

    #[test]
    fn multiply_matches_brighten() {
        let brightened = create_grays().brighten(0.175);
        let multiplied = create_grays().apply_source_transforms(&[SourceTransform::Multiply { factor: 1f32 + 0.175 }]);
        assert_eq!(brightened.lightness, multiplied.lightness);
    }

    #[test]
    fn contrast_spreads_around_the_range_middle() {
        let palette = create_grays();
        let middle = palette.get_range_middle(palette.ranges.get_core_range(PaletteIndex::from(0usize)));
        let spread = create_grays().apply_source_transforms(&[SourceTransform::Contrast { amount: 0.5, pivot: None }]);
        for position in 1..4 {
            let expected = middle + (palette.lightness[position] - middle) * 1.5;
            assert!((spread.lightness[position] - expected).abs() < 0.2, "{position}: {} vs {expected}", spread.lightness[position]);
        }
        // The ends go as far as black and white allow
        assert!(spread.lightness[0] < 0.5 && spread.lightness[4] > palette.lightness[4]);
        // The middle gray stays near its place; a fixed pivot moves it
        let pinned = create_grays().apply_source_transforms(&[SourceTransform::Contrast { amount: 0.5, pivot: Some(0f32) }]);
        assert!(pinned.lightness[2] > palette.lightness[2] * 1.4);
    }

    #[test]
    fn lenient_mappings_keep_what_resolves() {
        let source = create_grays();
        let target = create_palette(&[("Grayscale", &[[0, 0, 0], [128, 128, 128], [255, 255, 255]])]);
        let pairs = vec![("Gray".to_string(), "Grayscale".to_string()), ("Red".to_string(), "Crimson".to_string())];
        let (mapping, problems) =
            PaletteMapping::create_lenient(&pairs, source.get_range_set(), target.get_range_set());
        assert_eq!(problems.len(), 2, "{problems:?}");
        let mapped = source.get_mapped_indices(&mapping, &target);
        assert_eq!(&mapped[5..], &[None, None, None]);
        // Darkest to black, the lightest to white, five grays onto three
        assert_eq!(mapped[0], Some(PaletteIndex::from(0usize)));
        assert_eq!(mapped[4], Some(PaletteIndex::from(2usize)));
        assert!(PaletteMapping::create_between(&pairs, source.get_range_set(), target.get_range_set()).is_err());
    }
}
