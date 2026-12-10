use palette::color_difference::EuclideanDistance;
use std::path::Path;

use crate::LoadedImage;
use crate::color::{ConvertibleColor, PaletteColor};

mod mapping;
mod mask;
#[cfg(feature = "plot")]
mod plot;
mod range;
mod save;
mod transform;

pub use crate::error::{
    ImageError, MappingError, PaletteConstructionError, PaletteError, PaletteRetrievalError,
};
pub use crate::geometry::{Axis, ScaleFactor};
pub use crate::indexed_image::{IndexedImage, Pixel};
pub use crate::placement::Placement;
pub use mapping::{PaletteMapping, StoredMapping};
pub use mask::{Mask, MaskType};
pub use range::{
    PaletteIndex, PaletteRange, PaletteRangeName, RangeDefinition, RangeField, RangeId,
    RangeSelector, RangeSet, StoredRange,
};
pub use save::ImageFormat;
pub use transform::{Amounts, LightnessOp, SourceTransform, Transform};

#[derive(Debug, Clone)]
pub struct Palette {
    colors: Vec<PaletteColor>,
    /// Perceived lightness of each color
    lightness: Vec<f32>,
    /// Member colors of each range, ordered by perceived lightness
    members_by_lightness: Vec<Vec<(f32, PaletteIndex)>>,
    ranges: RangeSet,
    image_width: u32,
    image_height: u32,
}

impl Palette {
    pub fn new(image: LoadedImage, definition_path: &Path) -> Result<Self, PaletteError> {
        let colors: Vec<PaletteColor> = image
            .image
            .pixels()
            .map(|color| ConvertibleColor::from(*color).into())
            .collect();
        let ranges = RangeSet::load(definition_path, colors.len())?;
        Ok(Palette::create_from_colors(
            colors,
            ranges,
            image.image.width(),
            image.image.height(),
        ))
    }

    fn create_from_colors(
        colors: Vec<PaletteColor>,
        ranges: RangeSet,
        image_width: u32,
        image_height: u32,
    ) -> Self {
        let lightness: Vec<f32> = colors
            .iter()
            .map(|color| ConvertibleColor::from(*color).get_perceived_lightness())
            .collect();
        let members_by_lightness = ranges
            .get_range_ids()
            .map(|range| {
                let mut members: Vec<(f32, PaletteIndex)> = ranges
                    .get_member_colors(range)
                    .iter()
                    .map(|index| (lightness[index.get_position()], *index))
                    .collect();
                members.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
                members
            })
            .collect();
        Palette {
            colors,
            lightness,
            members_by_lightness,
            ranges,
            image_width,
            image_height,
        }
    }

    /// Rebuilds the lightness caches for new colors under the same ranges
    fn replace_colors(self, colors: Vec<PaletteColor>) -> Self {
        Palette::create_from_colors(colors, self.ranges, self.image_width, self.image_height)
    }

    pub fn len(&self) -> usize {
        self.colors.len()
    }

    /// The color at `index`; panics outside the palette
    pub fn get_color(&self, index: PaletteIndex) -> ConvertibleColor {
        ConvertibleColor::from(self.colors[index.get_position()])
    }

    /// Perceived lightness of the color at `index`; panics outside the
    /// palette
    pub fn get_lightness(&self, index: PaletteIndex) -> f32 {
        self.lightness[index.get_position()]
    }

    /// Lightness and index of the range's members, darkest first, as
    /// `quantise_in_range` chooses among them
    pub fn get_members_by_lightness(&self, range: RangeId) -> &[(f32, PaletteIndex)] {
        &self.members_by_lightness[range.get_position()]
    }

    pub fn get_range_set(&self) -> &RangeSet {
        &self.ranges
    }

    pub fn get_range_id(&self, name: &PaletteRangeName) -> Result<RangeId, PaletteError> {
        Ok(self.ranges.get_range_id(name)?)
    }

    pub(crate) fn get_color_of_index(
        &self,
        index: &PaletteIndex,
    ) -> Result<ConvertibleColor, PaletteRetrievalError> {
        self.colors
            .get(index.get_position())
            .map(|color| ConvertibleColor::from(*color))
            .ok_or(PaletteRetrievalError::Color { index: *index })
    }

    /// A fresh pixel showing `index`, belonging to its core range
    pub(crate) fn create_pixel(&self, index: PaletteIndex, alpha: f32) -> Pixel {
        Pixel {
            index,
            range: self.ranges.get_core_range(index),
            real_lightness: self.lightness[index.get_position()],
            alpha,
        }
    }

    /// The palette's own colors laid out like the palette image
    pub fn create_own_indexed_image(&self) -> IndexedImage {
        let pixels = (0..self.len())
            .map(|position| self.create_pixel(PaletteIndex::from(position), 1f32))
            .collect();
        IndexedImage::create_from_pixels(
            self.image_width as usize,
            self.image_height as usize,
            pixels,
        )
    }

    pub fn create_filled_image(
        &self,
        width: usize,
        height: usize,
        index: PaletteIndex,
    ) -> Result<IndexedImage, PaletteError> {
        self.get_color_of_index(&index)?;
        Ok(IndexedImage::create_from_pixels(
            width,
            height,
            vec![self.create_pixel(index, 1f32); width * height],
        ))
    }

    /// A `width`×`height` image of exact palette indices, row by row; None
    /// is a fully transparent pixel
    pub fn create_indexed_image(
        &self,
        width: usize,
        height: usize,
        indices: &[Option<PaletteIndex>],
    ) -> Result<IndexedImage, PaletteError> {
        if indices.len() != width * height {
            return Err(ImageError::DimensionMismatch {
                operation: "create_indexed_image",
                expected: (width, height),
                found: (indices.len(), 1),
            }
            .into());
        }
        let pixels = indices
            .iter()
            .map(|index| match index {
                Some(index) => {
                    self.get_color_of_index(index)?;
                    Ok(self.create_pixel(*index, 1f32))
                }
                None => Ok(self.create_pixel(PaletteIndex::from(0usize), 0f32)),
            })
            .collect::<Result<Vec<_>, PaletteError>>()?;
        Ok(IndexedImage::create_from_pixels(width, height, pixels))
    }

    /// A `width`×`height` image of `range`, each pixel quantised from the
    /// real lightness `compute(x, y)`
    pub fn create_lightness_image(
        &self,
        width: usize,
        height: usize,
        range: RangeId,
        compute: impl Fn(usize, usize) -> f32,
    ) -> IndexedImage {
        let pixels = (0..width * height)
            .map(|position| {
                let real_lightness = compute(position % width, position / width);
                Pixel {
                    index: self.quantise_in_range(range, real_lightness),
                    range,
                    real_lightness,
                    alpha: 1f32,
                }
            })
            .collect();
        IndexedImage::create_from_pixels(width, height, pixels)
    }

    /// Nearest palette color by Oklab distance; ties go to the lowest index
    pub fn quantise(&self, color: ConvertibleColor) -> PaletteIndex {
        let distance = |candidate: &PaletteColor| candidate.inner.distance(color.inner.color);
        self.colors
            .iter()
            .enumerate()
            .min_by(|(_, x), (_, y)| distance(x).total_cmp(&distance(y)))
            .map(|(position, _)| PaletteIndex::from(position))
            .expect("palette has no colors")
    }

    /// Middle of the lightness span of the colors `range` quantises to
    pub(crate) fn get_range_middle(&self, range: RangeId) -> f32 {
        let members = &self.members_by_lightness[range.get_position()];
        match (members.first(), members.last()) {
            (Some((darkest, _)), Some((lightest, _))) => (darkest + lightest) / 2f32,
            _ => 50f32,
        }
    }

    /// Member of `range` nearest in perceived lightness; ties go to the darker
    pub fn quantise_in_range(&self, range: RangeId, lightness: f32) -> PaletteIndex {
        let members = &self.members_by_lightness[range.get_position()];
        let after = members.partition_point(|(member, _)| *member < lightness);
        let distance = |position: &usize| (members[*position].0 - lightness).abs();
        [after.checked_sub(1), (after < members.len()).then_some(after)]
            .into_iter()
            .flatten()
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))
            .map(|position| members[position].1)
            .expect("validated ranges are never empty")
    }

    /// Indexes an image by nearest color; each pixel keeps the source
    /// lightness as its real lightness
    pub fn quantise_image(&self, image: &LoadedImage) -> IndexedImage {
        let pixels = image
            .image
            .pixels()
            .map(|color| {
                let okcolor = ConvertibleColor::from(*color);
                Pixel {
                    real_lightness: okcolor.get_perceived_lightness(),
                    ..self.create_pixel(self.quantise(okcolor), okcolor.inner.alpha)
                }
            })
            .collect();
        IndexedImage::create_from_pixels(image.get_width(), image.get_height(), pixels)
    }
}
