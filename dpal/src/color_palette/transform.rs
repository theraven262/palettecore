use super::{Palette, PaletteRangeName, RangeField, RangeSelector};
use crate::color::{ConvertibleColor, PaletteColor};
use crate::error::PaletteRetrievalError;
use crate::indexed_image::IndexedImage;

pub enum Transform {
    Darken { amount: f32, range: RangeSelector },
    Invert { range: RangeSelector }, /*RemapByL { range: PaletteRangeName },*/
}

impl Palette {
    pub fn apply_transform(
        &self,
        image: &mut IndexedImage,
        transform: Transform,
    ) -> Result<IndexedImage, PaletteRetrievalError> {
        match transform {
            Transform::Darken { amount, range } => match range {
                RangeSelector::Own => self.darken_image(image, amount),
                RangeSelector::Named { range } => {
                    self.darken_image_in_range(image, amount, range, None)
                }
                RangeSelector::NamedOverride {
                    selector_field,
                    fallback_range,
                } => self.darken_image_in_range(image, amount, fallback_range, Some(selector_field)),
            },
            Transform::Invert { range } => match range {
                RangeSelector::Own => self.invert_image(image),
                RangeSelector::Named { range } => self.invert_image_in_range(image, range, None),
                RangeSelector::NamedOverride {
                    selector_field,
                    fallback_range,
                } => self.invert_image_in_range(image, fallback_range, Some(selector_field)),
            },
        }
    }

    fn darken_image(
        &self,
        image: &mut IndexedImage,
        amount: f32,
    ) -> Result<IndexedImage, PaletteRetrievalError> {
        image
            .colors
            .iter_mut()
            .enumerate()
            .try_for_each(|(position, index)| {
                let mut color = self.get_color_of_index(index)?;
                color.darken(amount);
                image.real_colors[position] = color;
                let range = self.get_range_of_index(&index)?;
                *index = self.quantise_in_range(range, color)?;
                Ok::<(), PaletteRetrievalError>(())
            })?;
        Ok(image.clone())
    }

    fn darken_image_in_range(
        &self,
        image: &mut IndexedImage,
        amount: f32,
        range: PaletteRangeName,
        field: Option<RangeField>,
    ) -> Result<IndexedImage, PaletteRetrievalError> {
        image
            .colors
            .iter_mut()
            .enumerate()
            .try_for_each(|(position, index)| {
                let mut color = self.get_color_of_index(&index)?;
                color.darken(amount);
                image.real_colors[position] = color;
                let target_range = self.resolve_target_range(index, &range, field)?;
                *index = self.quantise_in_range(target_range, color)?;
                Ok::<(), PaletteRetrievalError>(())
            })?;
        Ok(image.clone())
    }

    fn invert_image(
        &self,
        image: &mut IndexedImage,
    ) -> Result<IndexedImage, PaletteRetrievalError> {
        image
            .colors
            .iter_mut()
            .enumerate()
            .try_for_each(|(position, index)| {
                let mut color = self.get_color_of_index(index)?;
                color.invert();
                image.real_colors[position] = color;
                let range = self.get_range_of_index(&index)?;
                *index = self.quantise_in_range(range, color)?;
                Ok::<(), PaletteRetrievalError>(())
            })?;
        Ok(image.clone())
    }

    fn invert_image_in_range(
        &self,
        image: &mut IndexedImage,
        range: PaletteRangeName,
        field: Option<RangeField>,
    ) -> Result<IndexedImage, PaletteRetrievalError> {
        image
            .colors
            .iter_mut()
            .enumerate()
            .try_for_each(|(position, index)| {
                let mut color = self.get_color_of_index(index)?;
                color.invert();
                image.real_colors[position] = color;
                let target_range = self.resolve_target_range(index, &range, field)?;
                *index = self.quantise_in_range(target_range, color)?;
                Ok::<(), PaletteRetrievalError>(())
            })?;
        Ok(image.clone())
    }

    pub fn brighten(&mut self, amount: f32) {
        self.colors.iter_mut().for_each(|(_, color)| {
            let mut actual_color: ConvertibleColor = (*color).into();
            actual_color.lighten_fixed(amount);
            *color = actual_color.into();
        });
    }

    pub fn contrast(&mut self, amount: f32) {
        self.colors
            .iter_mut()
            .for_each(|(_, color)| {
                let mut conv_color = ConvertibleColor::from(*color);
                conv_color.set_perceived_lightness(conv_color.get_perceived_lightness() * (1.0 + amount));
                *color = PaletteColor::from(conv_color)
            });
    }
}
