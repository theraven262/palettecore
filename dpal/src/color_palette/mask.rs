use image::{GrayImage, Luma};
use std::path::Path;

use super::RangeId;
use crate::error::{ImageError, PaletteError};
use crate::indexed_image::IndexedImage;
use crate::placement::Placement;

#[derive(Debug, Clone)]
pub struct Mask {
    width: usize,
    height: usize,
    pub(crate) inner: Vec<bool>,
}

#[derive(Debug, Clone, Copy)]
pub enum MaskType {
    /// Pixels whose real lightness is below `lightness` (0..=1)
    Step { lightness: f32 },
    /// Pixels belonging to `range`
    Range { range: RangeId },
}

impl Mask {
    pub fn create_filled(width: usize, height: usize, value: bool) -> Mask {
        Mask {
            width,
            height,
            inner: vec![value; width * height],
        }
    }
    /// A mask of `values`, row by row; there must be `width`×`height`
    pub fn create_from_values(width: usize, height: usize, values: Vec<bool>) -> Result<Mask, PaletteError> {
        if values.len() != width * height {
            return Err(ImageError::DimensionMismatch {
                operation: "create_from_values",
                expected: (width, height),
                found: (values.len(), 1),
            }
            .into());
        }
        Ok(Mask {
            width,
            height,
            inner: values,
        })
    }

    pub(crate) fn get(&self, position: usize) -> bool {
        self.inner[position]
    }
    /// Whether each pixel is set, row by row
    pub fn get_values(&self) -> &[bool] {
        &self.inner
    }
    pub fn get_width(&self) -> usize {
        self.width
    }
    pub fn get_height(&self) -> usize {
        self.height
    }

    /// This mask placed on a `width`×`height` image; uncovered pixels are unset
    pub fn place(&self, width: usize, height: usize, placement: Placement) -> Mask {
        if (width, height, placement) == (self.width, self.height, Placement::default()) {
            return self.clone();
        }
        let inner = (0..width * height)
            .map(|position| {
                placement
                    .locate(position % width, position / width, self.width, self.height)
                    .is_some_and(|source| self.inner[source])
            })
            .collect();
        Mask {
            width,
            height,
            inner,
        }
    }

    pub fn invert(mut self) -> Mask {
        self.inner.iter_mut().for_each(|value| *value = !*value);
        self
    }

    /// Set where both masks are set; `other` is placed on this mask
    pub fn intersect(self, other: &Mask, placement: Placement) -> Mask {
        self.merge(other, placement, |a, b| a && b)
    }

    /// Set where either mask is set; `other` is placed on this mask
    pub fn unite(self, other: &Mask, placement: Placement) -> Mask {
        self.merge(other, placement, |a, b| a || b)
    }

    fn merge(mut self, other: &Mask, placement: Placement, merge: fn(bool, bool) -> bool) -> Mask {
        let other = other.place(self.width, self.height, placement);
        self.inner
            .iter_mut()
            .zip(&other.inner)
            .for_each(|(value, other_value)| *value = merge(*value, *other_value));
        self
    }

    /// Saves as a grayscale image, set pixels white
    pub fn save(&self, path: &Path) -> Result<(), PaletteError> {
        let mut image = GrayImage::new(self.width as u32, self.height as u32);
        self.inner.iter().enumerate().for_each(|(position, value)| {
            image.put_pixel(
                (position % self.width) as u32,
                (position / self.width) as u32,
                Luma([if *value { 255 } else { 0 }]),
            )
        });
        image.save(path).map_err(|error| {
            ImageError::SaveError {
                path: path.display().to_string(),
                inner: error.to_string(),
            }
            .into()
        })
    }
}

impl IndexedImage {
    pub fn make_mask(&self, mask_type: MaskType) -> Mask {
        let inner = self
            .pixels
            .iter()
            .map(|pixel| match mask_type {
                MaskType::Step { lightness } => pixel.real_lightness < lightness * 100f32,
                MaskType::Range { range } => pixel.range == range,
            })
            .collect();
        Mask {
            width: self.width,
            height: self.height,
            inner,
        }
    }

    /// Pixels that are not fully transparent
    pub fn make_alpha_mask(&self) -> Mask {
        Mask {
            width: self.width,
            height: self.height,
            inner: self.pixels.iter().map(|pixel| pixel.alpha > 0f32).collect(),
        }
    }

    /// Opaque where `mask` is set, fully transparent elsewhere; the indices
    /// stay, so transparent pixels keep their color for later use
    pub fn apply_alpha_mask(mut self, mask: &Mask) -> Result<IndexedImage, PaletteError> {
        if (mask.width, mask.height) != (self.width, self.height) {
            return Err(ImageError::DimensionMismatch {
                operation: "apply_alpha_mask",
                expected: (self.width, self.height),
                found: (mask.width, mask.height),
            }
            .into());
        }
        self.pixels
            .iter_mut()
            .zip(&mask.inner)
            .for_each(|(pixel, set)| pixel.alpha = if *set { 1f32 } else { 0f32 });
        Ok(self)
    }

    /// Pixels belonging to any of `ranges`
    pub fn make_range_mask(&self, ranges: &[RangeId]) -> Mask {
        Mask {
            width: self.width,
            height: self.height,
            inner: self
                .pixels
                .iter()
                .map(|pixel| ranges.contains(&pixel.range))
                .collect(),
        }
    }
}
