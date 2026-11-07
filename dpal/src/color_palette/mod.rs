use palette::color_difference::EuclideanDistance;
use std::collections::HashMap;
use std::fs;
use std::ops::Sub;
use std::path::PathBuf;

use crate::LoadedImage;
use crate::color::{ConvertibleColor, PaletteColor};

mod mapping;
mod mask;
#[cfg(feature = "plot")]
mod plot;
mod range;
mod save;
mod transform;

pub use crate::error::{PaletteConstructionError, PaletteError, PaletteRetrievalError};
pub use crate::indexed_image::{Elements, IndexedImage};
pub use mapping::PaletteMapping;
pub use mask::{Mask, MaskType};
pub use range::{PaletteIndex, PaletteRange, PaletteRangeName, RangeField, RangeSelector, StoredRange};
pub use transform::Transform;

pub struct Palette {
    colors: HashMap<PaletteIndex, PaletteColor>,
    ranges: HashMap<PaletteRangeName, PaletteRange>,
    image_width: u32,
    image_height: u32,
}

impl Palette {
    pub fn new(
        image: LoadedImage,
        definition_path: PathBuf,
    ) -> Result<Self, PaletteConstructionError> {
        let mut palette_colors: HashMap<PaletteIndex, PaletteColor> = HashMap::new();
        let _ = image.image.pixels().enumerate().for_each(|(index, color)| {
            palette_colors.insert(index.into(), ConvertibleColor::from(*color).into());
        });

        let ranges_source: Vec<StoredRange> = ron::from_str(&fs::read_to_string(definition_path)?)?;
        let mut ranges: HashMap<PaletteRangeName, PaletteRange> = HashMap::new();

        ranges_source.iter().for_each(|stored_range| {
            ranges.insert(
                stored_range.name.clone().into(),
                PaletteRange::from(stored_range),
            );
            ()
        });
        Ok(Palette {
            colors: palette_colors,
            ranges: ranges,
            image_width: image.image.width(),
            image_height: image.image.height(),
        })
    }

    pub fn len(&self) -> usize {
        self.colors.len()
    }

    pub fn create_own_indexed_image(&self) -> IndexedImage {
        let colors = self.generate_index_vec(self.len(), Elements::Ascending);
        let real_colors: Vec<ConvertibleColor> = self
            .generate_index_vec(self.len(), Elements::Ascending)
            .iter()
            .map(|index| self.get_color_of_index(index).unwrap())
            .collect();
        let mut image = IndexedImage::new(self.image_width as usize, self.image_height as usize);
        image.fill(colors);
        image.fill_real(real_colors);
        image
    }

    fn generate_index_vec(&self, length: usize, content: Elements) -> Vec<PaletteIndex> {
        match content {
            Elements::Ascending => (0..length).map(|e| PaletteIndex::from(e)).collect(),
            Elements::Descending => (length..0).map(|e| PaletteIndex::from(e)).collect(),
            Elements::Constant { value } => (0..length)
                .map(|_| PaletteIndex::from(value.clone()))
                .collect(),
        }
    }

    fn get_color_of_index(
        &self,
        index: &PaletteIndex,
    ) -> Result<ConvertibleColor, PaletteRetrievalError> {
        Ok(self
            .colors
            .get(index)
            .copied()
            .ok_or(PaletteRetrievalError::Color {
                index: index.clone(),
            })?
            .into())
    }

    pub fn quantise(&self, color: ConvertibleColor) -> PaletteIndex {
        self.colors
            .iter()
            .min_by(|(_, x), (_, y)| {
                x.inner
                    .distance(color.inner.color)
                    .partial_cmp(&y.inner.distance(color.inner.color))
                    .unwrap()
            })
            .unwrap()
            .clone()
            .0
            .clone()
    }

    pub fn quantise_in_range(
        &self,
        range_name: &PaletteRangeName,
        color: ConvertibleColor,
    ) -> Result<PaletteIndex, PaletteRetrievalError> {
        let target = color.get_perceived_lightness();
        Ok(self
            .get_colors_in_range(range_name)?
            .iter()
            .min_by(|(_, x), (_, y)| {
                x.get_perceived_lightness()
                    .sub(target)
                    .abs()
                    .partial_cmp(&y.get_perceived_lightness().sub(target).abs())
                    .unwrap()
            })
            .unwrap()
            .clone()
            .0)
    }

    pub fn quantise_image(&self, image: LoadedImage) -> IndexedImage {
        let mut result =
            IndexedImage::new(image.image.width() as usize, image.image.height() as usize);
        image.image.pixels().enumerate().for_each(|(index, color)| {
            let okcolor = ConvertibleColor::from(*color);
            result.colors[index] = self.quantise(okcolor);
            result.alpha[index] = okcolor.inner.alpha;
        });
        result
    }
}
