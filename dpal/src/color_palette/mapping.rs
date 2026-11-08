use std::collections::HashMap;
use std::fs;
use std::path::Path;

use super::{Palette, PaletteIndex, RangeId, RangeSet};
use crate::error::{MappingError, PaletteError};
use crate::indexed_image::{IndexedImage, Pixel};
use crate::placement::Placement;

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

    /// The (source, target) range name pairs of a .map file, unchecked
    pub fn read_pairs(path: &Path) -> Result<Vec<(String, String)>, PaletteError> {
        let text = fs::read_to_string(path).map_err(|error| MappingError::ReadError {
            inner: format!("{}: {error}", path.display()),
        })?;
        ron::from_str(&text).map_err(|error| {
            MappingError::ReadError {
                inner: format!("{}: {error}", path.display()),
            }
            .into()
        })
    }

    /// `origin` names the mapping in problems: its path, or empty
    fn create(
        pairs: &[(String, String)],
        source: &RangeSet,
        target: &RangeSet,
        require_complete: bool,
        origin: &str,
    ) -> Result<Self, PaletteError> {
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
        if !problems.is_empty() {
            return Err(MappingError::InvalidMapping {
                path: origin.to_string(),
                problems,
            }
            .into());
        }
        Ok(PaletteMapping { targets })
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
        let colors = (0..self.len())
            .map(|position| {
                let source_range = self.ranges.get_core_range(PaletteIndex::from(position));
                let target_range = mapping.get_target_range(source_range).ok_or_else(|| {
                    MappingError::Unmapped {
                        name: self.ranges.get_range_name(source_range).clone(),
                    }
                })?;
                let index =
                    target_palette.quantise_in_range(target_range, self.lightness[position]);
                Ok(target_palette.colors[index.get_position()])
            })
            .collect::<Result<Vec<_>, PaletteError>>()?;
        Ok(self.replace_colors(colors))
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
