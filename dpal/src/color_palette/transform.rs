use super::{Palette, RangeField, RangeId, RangeSelector};
use crate::color::{ConvertibleColor, PaletteColor};
use crate::error::PaletteError;
use crate::indexed_image::{IndexedImage, Pixel};
use crate::placement::Placement;

/// Lightness operations on real lightness L (unclamped, about 0..=100)
/// with amount a
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LightnessOp {
    /// L · (1 − a)
    Darken,
    /// L · (1 + a)
    Brighten,
    /// L · a
    Multiply,
    /// 100 − L, ignoring a
    Invert,
    /// L + 100 · a
    Add,
    /// P + (L − P) · (1 + a): spreads lightness away from the pivot P (0 to
    /// 100), or pulls it in for negative a. Without a pivot, P is the
    /// middle of the lightness span of the pixel's range
    Contrast { pivot: Option<f32> },
}

impl LightnessOp {
    /// `range_middle` is the middle lightness of the pixel's range
    fn compute_lightness(&self, lightness: f32, amount: f32, range_middle: f32) -> f32 {
        match self {
            LightnessOp::Darken => lightness * (1f32 - amount),
            LightnessOp::Brighten => lightness * (1f32 + amount),
            LightnessOp::Multiply => lightness * amount,
            LightnessOp::Invert => 100f32 - lightness,
            LightnessOp::Add => lightness + 100f32 * amount,
            LightnessOp::Contrast { pivot } => {
                let pivot = pivot.unwrap_or(range_middle);
                pivot + (lightness - pivot) * (1f32 + amount)
            }
        }
    }
}

/// Amount of a lightness operation, constant or per pixel
#[derive(Debug, Clone)]
pub enum Amounts {
    Constant(f32),
    /// One amount per pixel of the image operated on; None leaves the
    /// pixel untouched
    PerPixel {
        width: usize,
        height: usize,
        values: Vec<Option<f32>>,
    },
}

impl Amounts {
    /// Amounts of `scale · L / 100` read from the real lightness of
    /// `source` placed on a `width`×`height` image
    pub fn create_from_image(
        source: &IndexedImage,
        width: usize,
        height: usize,
        placement: Placement,
        scale: f32,
    ) -> Self {
        let values = (0..width * height)
            .map(|position| {
                placement
                    .locate(position % width, position / width, source.width, source.height)
                    // Fully transparent pixels have no effect
                    .filter(|source_position| source.pixels[*source_position].alpha > 0f32)
                    .map(|source_position| {
                        scale * source.pixels[source_position].real_lightness / 100f32
                    })
            })
            .collect();
        Amounts::PerPixel {
            width,
            height,
            values,
        }
    }

    fn get(&self, position: usize) -> Option<f32> {
        match self {
            Amounts::Constant(amount) => Some(*amount),
            Amounts::PerPixel { values, .. } => values[position],
        }
    }
}

/// Constant lightness operations with a range selector, as used by
/// colormap generation
#[derive(Debug, Clone, Copy)]
pub enum Transform {
    Darken { amount: f32, range: RangeSelector },
    Brighten { amount: f32, range: RangeSelector },
    Invert { range: RangeSelector },
}

impl Palette {
    pub fn apply_transform(&self, image: &IndexedImage, transform: Transform) -> IndexedImage {
        let (op, amount, selector) = match transform {
            Transform::Darken { amount, range } => (LightnessOp::Darken, amount, range),
            Transform::Brighten { amount, range } => (LightnessOp::Brighten, amount, range),
            Transform::Invert { range } => (LightnessOp::Invert, 0f32, range),
        };
        self.apply_lightness_unchecked(image, op, &Amounts::Constant(amount), selector)
    }

    /// Computes each pixel's new real lightness and quantises it into the
    /// selected range
    pub fn apply_lightness(
        &self,
        image: &IndexedImage,
        op: LightnessOp,
        amounts: &Amounts,
        selector: RangeSelector,
    ) -> Result<IndexedImage, PaletteError> {
        if let Amounts::PerPixel { width, height, .. } = amounts {
            image.check_dimensions("apply_lightness", *width, *height)?;
        }
        Ok(self.apply_lightness_unchecked(image, op, amounts, selector))
    }

    fn apply_lightness_unchecked(
        &self,
        image: &IndexedImage,
        op: LightnessOp,
        amounts: &Amounts,
        selector: RangeSelector,
    ) -> IndexedImage {
        let pixels = image
            .pixels
            .iter()
            .enumerate()
            .map(|(position, pixel)| {
                let Some(amount) = amounts.get(position) else {
                    return *pixel;
                };
                let range = self.resolve_target_range(pixel.range, selector);
                let real_lightness =
                    op.compute_lightness(pixel.real_lightness, amount, self.get_range_middle(range));
                // An operation that changes nothing keeps the index, which
                // may differ from the lightness-nearest one (Load picks the
                // Oklab-nearest color)
                if real_lightness == pixel.real_lightness && range == pixel.range {
                    return *pixel;
                }
                Pixel {
                    index: self.quantise_in_range(range, real_lightness),
                    range,
                    real_lightness,
                    alpha: pixel.alpha,
                }
            })
            .collect();
        IndexedImage::create_from_pixels(image.width, image.height, pixels)
    }

    fn resolve_target_range(&self, own: RangeId, selector: RangeSelector) -> RangeId {
        match selector {
            RangeSelector::Own => own,
            RangeSelector::Named { range } => range,
            RangeSelector::NamedOverride {
                selector_field: RangeField::DarkRange,
                fallback_range,
            } => self.ranges.get_dark_range(own).unwrap_or(fallback_range),
        }
    }

    /// Raises every palette color's perceived lightness by `amount · 100`
    pub fn lighten(self, amount: f32) -> Self {
        let colors = self
            .colors
            .iter()
            .map(|color| {
                let mut actual_color = ConvertibleColor::from(*color);
                actual_color.lighten_fixed(amount);
                PaletteColor::from(actual_color)
            })
            .collect();
        self.replace_colors(colors)
    }

    /// Scales every palette color's perceived lightness by `1 + amount`
    pub fn brighten(self, amount: f32) -> Self {
        let colors = self
            .colors
            .iter()
            .map(|color| {
                let mut actual_color = ConvertibleColor::from(*color);
                actual_color.set_perceived_lightness(
                    actual_color.get_perceived_lightness() * (1.0 + amount),
                );
                PaletteColor::from(actual_color)
            })
            .collect();
        self.replace_colors(colors)
    }
}
