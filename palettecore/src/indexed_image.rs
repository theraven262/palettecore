use crate::color_palette::{Mask, PaletteIndex, RangeId};
use crate::error::{ImageError, PaletteError};
use crate::placement::Placement;

/// One pixel of an indexed image; all fields travel together through
/// every operation
#[derive(Debug, Clone, Copy)]
pub struct Pixel {
    pub(crate) index: PaletteIndex,
    /// Range the pixel belongs to: set when the pixel is created and changed
    /// only by remaps and transforms targeting another range
    pub(crate) range: RangeId,
    /// Perceived lightness the last color-producing operation aimed for,
    /// before quantisation; lightness operations and masks read this
    pub(crate) real_lightness: f32,
    pub(crate) alpha: f32,
}

impl Pixel {
    pub fn get_index(&self) -> PaletteIndex {
        self.index
    }
    pub fn get_range(&self) -> RangeId {
        self.range
    }
    pub fn get_real_lightness(&self) -> f32 {
        self.real_lightness
    }
    pub fn get_alpha(&self) -> f32 {
        self.alpha
    }
}

#[derive(Debug, Clone)]
pub struct IndexedImage {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) pixels: Vec<Pixel>,
}

impl IndexedImage {
    pub(crate) fn create_from_pixels(width: usize, height: usize, pixels: Vec<Pixel>) -> Self {
        debug_assert_eq!(width * height, pixels.len());
        IndexedImage {
            width,
            height,
            pixels,
        }
    }

    pub fn get_width(&self) -> usize {
        self.width
    }

    pub fn get_height(&self) -> usize {
        self.height
    }

    pub fn get_pixels(&self) -> &[Pixel] {
        &self.pixels
    }

    pub fn get_indices(&self) -> Vec<PaletteIndex> {
        self.pixels.iter().map(|pixel| pixel.index).collect()
    }

    pub(crate) fn check_dimensions(
        &self,
        operation: &'static str,
        width: usize,
        height: usize,
    ) -> Result<(), PaletteError> {
        match (self.width, self.height) == (width, height) {
            true => Ok(()),
            false => Err(ImageError::DimensionMismatch {
                operation,
                expected: (self.width, self.height),
                found: (width, height),
            }
            .into()),
        }
    }

    /// Copies all pixels of `row` into row `rownum`; `row` must hold exactly
    /// as many pixels as this image is wide, whatever its own shape
    pub fn blit_row(&mut self, rownum: usize, row: &IndexedImage) -> Result<(), PaletteError> {
        if rownum >= self.height {
            return Err(ImageError::RowOutOfBounds {
                row: rownum,
                height: self.height,
            }
            .into());
        }
        if row.pixels.len() != self.width {
            return Err(ImageError::DimensionMismatch {
                operation: "blit_row",
                expected: (self.width, 1),
                found: (row.width, row.height),
            }
            .into());
        }
        self.pixels[rownum * self.width..(rownum + 1) * self.width].copy_from_slice(&row.pixels);
        Ok(())
    }

    /// Takes the pixels of `other` wherever `mask` is set; all three must
    /// have the same dimensions
    pub fn combine(self, other: &IndexedImage, mask: &Mask) -> Result<Self, PaletteError> {
        self.check_dimensions("combine", other.width, other.height)?;
        self.combine_at(other, Placement::default(), mask)
    }

    /// Takes the pixels of `other`, placed on this image, wherever `mask`
    /// is set and `other` covers the pixel with a pixel that is not fully
    /// transparent; `mask` must match this image
    pub fn combine_at(
        mut self,
        other: &IndexedImage,
        placement: Placement,
        mask: &Mask,
    ) -> Result<Self, PaletteError> {
        self.check_dimensions("combine", mask.get_width(), mask.get_height())?;
        let width = self.width;
        self.pixels
            .iter_mut()
            .enumerate()
            .filter(|(position, _)| mask.get(*position))
            .for_each(|(position, pixel)| {
                if let Some(source) =
                    placement.locate(position % width, position / width, other.width, other.height)
                    && other.pixels[source].alpha > 0f32
                {
                    *pixel = other.pixels[source];
                }
            });
        Ok(self)
    }
}
