use super::{Palette, RangeField, RangeId, RangeSelector};
use crate::color::{ConvertibleColor, PaletteColor};
use crate::indexed_image::{IndexedImage, Pixel};

/// Lightness operations: each computes from the pixel's real lightness and
/// quantises the result into the selected range
#[derive(Debug, Clone, Copy)]
pub enum Transform {
    Darken { amount: f32, range: RangeSelector },
    Invert { range: RangeSelector },
}

impl Transform {
    fn compute_lightness(&self, lightness: f32) -> f32 {
        match self {
            Transform::Darken { amount, .. } => lightness * (1f32 - amount),
            Transform::Invert { .. } => 100f32 - lightness,
        }
    }

    fn get_selector(&self) -> RangeSelector {
        match self {
            Transform::Darken { range, .. } | Transform::Invert { range } => *range,
        }
    }
}

impl Palette {
    pub fn apply_transform(&self, image: &IndexedImage, transform: Transform) -> IndexedImage {
        let selector = transform.get_selector();
        let pixels = image
            .pixels
            .iter()
            .map(|pixel| {
                let real_lightness = transform.compute_lightness(pixel.real_lightness);
                let range = self.resolve_target_range(pixel.range, selector);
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

    pub fn brighten(self, amount: f32) -> Self {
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

    pub fn apply_contrast(self, amount: f32) -> Self {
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
