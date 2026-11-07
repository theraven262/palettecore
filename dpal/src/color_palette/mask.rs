use super::{Palette, PaletteRangeName};
use crate::error::PaletteRetrievalError;
use crate::indexed_image::IndexedImage;

#[derive(Debug, Clone)]
pub struct Mask {
    width: usize,
    height: usize,
    pub(crate) inner: Vec<bool>,
}

pub enum MaskType {
    Step { lightness: f32 },
    Range { range: PaletteRangeName },
}

impl From<&IndexedImage> for Mask {
    fn from(value: &IndexedImage) -> Self {
        Mask {
            width: *value.get_width(),
            height: *value.get_height(),
            inner: vec![false; *value.get_width() * *value.get_height()],
        }
    }
}

impl Mask {
    pub(crate) fn get(&self, value: usize) -> bool {
        self.inner[value]
    }
}

impl Palette {
    pub fn make_mask(
        &self,
        image: &IndexedImage,
        mask_type: MaskType,
    ) -> Result<Mask, PaletteRetrievalError> {
        let mut mask = Mask::from(image);
        match mask_type {
            MaskType::Step { lightness } => image
                .get_real_colors()
                .iter()
                .enumerate()
                .try_for_each(|(position, color)| {
                    mask.inner[position] = color.get_perceived_lightness() < lightness * 100f32;
                    Ok::<(), PaletteRetrievalError>(())
                }),
            MaskType::Range { range } => {
                _ = image
                    .colors
                    .iter()
                    .enumerate()
                    .try_for_each(|(position, index)| {
                        let other_range = self.get_range_of_index(index)?.clone();
                        mask.inner[position] = other_range == range;
                        Ok::<(), PaletteRetrievalError>(())
                    });
                Ok::<(), PaletteRetrievalError>(())
            }
        }?;
        Ok(mask)
    }
}
