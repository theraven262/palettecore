use std::path::Path;

use clap::ValueEnum;
use palettecore::color_palette::{
    IndexedImage, MaskType, Palette, PaletteError, PaletteIndex, PaletteRangeName, RangeField,
    RangeId, RangeSelector, Transform,
};

pub struct Colormap {
    image: IndexedImage,
    dark_range: RangeId,
    invuln_range: RangeId,
    falloff: Falloff,
    exponent: f32,
    dark_level: f32,
    black_distance: f32,
}

#[derive(Debug, Clone, Copy, Default, ValueEnum)]
pub enum Falloff {
    #[default]
    Linear,
    Gamma,
    /// Dims light rather than lightness; exponent 1.0 matches vanilla Doom,
    /// lower values keep the far rows brighter (0.45 is physical dimming)
    Light,
}

impl Colormap {
    pub fn new(
        palette: &Palette,
        dark_range: PaletteRangeName,
        invuln_range: PaletteRangeName,
        falloff: Falloff,
        exponent: f32,
        dark_level: f32,
        black_distance: f32,
    ) -> Result<Self, PaletteError> {
        let colormap = Colormap {
            image: palette.create_filled_image(palette.len(), 34usize, PaletteIndex::default())?,
            dark_range: palette.get_range_id(&dark_range)?,
            invuln_range: palette.get_range_id(&invuln_range)?,
            falloff,
            exponent,
            dark_level,
            black_distance,
        }
        .populate(palette)?;
        Ok(colormap)
    }
    fn calculate_gradient(step: usize, falloff: &Falloff, exponent: &f32) -> f32 {
        match falloff {
            Falloff::Linear => step as f32 / 31f32,
            Falloff::Gamma => (step as f32 / 31f32).powf(*exponent),
            Falloff::Light => 1f32 - (1f32 - step as f32 / 32f32).powf(*exponent),
        }
    }
    fn populate(mut self, palette: &Palette) -> Result<Self, PaletteError> {
        for n in 0..32 {
            let row = palette.create_own_indexed_image();
            let amount = Colormap::calculate_gradient(n, &self.falloff, &self.exponent);
            let black_row =
                palette.create_filled_image(row.get_width(), row.get_height(), PaletteIndex::default())?;
            let row_image = palette.apply_transform(
                &row,
                Transform::Darken {
                    amount,
                    range: RangeSelector::Own,
                },
            );
            let black_mask = row_image.make_mask(MaskType::Step {
                lightness: self.black_distance,
            });
            let dark_mask = row_image.make_mask(MaskType::Step {
                lightness: self.dark_level,
            });
            let dark_image = palette.apply_transform(
                &row,
                Transform::Darken {
                    amount,
                    range: RangeSelector::NamedOverride {
                        selector_field: RangeField::DarkRange,
                        fallback_range: self.dark_range,
                    },
                },
            );

            let row_image = row_image
                .combine(&dark_image, &dark_mask)?
                .combine(&black_row, &black_mask)?;

            self.image.blit_row(n, &row_image)?;
        }
        let row = palette.apply_transform(
            &palette.create_own_indexed_image(),
            Transform::Invert {
                range: RangeSelector::Named {
                    range: self.invuln_range,
                },
            },
        );
        self.image.blit_row(32, &row)?;
        Ok(self)
    }
    /*
    fn fade(mut self) -> Self {
        self.colors = self
            .colors
            .iter_mut()
            .enumerate()
            .map(|(rownum, row)| {
                row.iter_mut()
                    .map(|color| {
                        if rownum < 32 {
                            let nrm_row = (rownum as f32) / 31f32;
                            color.darken(nrm_row);
                        } else if rownum == 32 {
                            color.inner.l = 1.0 - color.inner.l;
                        } else if rownum == 33 {
                            color.darken(1.0);
                        }
                        *color
                    })
                    .collect()
            })
            .collect();
        self
    }*/

    pub fn save(self, palette: &Palette, path: &Path) -> Result<(), PaletteError> {
        palette.save_image(&self.image, path)
    }
}
