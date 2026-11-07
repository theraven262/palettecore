use std::{ops::{Add}, path::PathBuf};

use dpal::color_palette::{
    IndexedImage, MaskType, Palette, PaletteRangeName, PaletteRetrievalError, RangeField,
    RangeSelector,
    Transform,
};
use clap::ValueEnum;

pub struct Colormap {
    image: IndexedImage,
    dark_range: PaletteRangeName,
    invuln_range: PaletteRangeName,
    falloff: Falloff,
    exponent: f32,
    dark_level: f32,
    black_distance: f32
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
        black_distance: f32
    ) -> Result<Self, PaletteRetrievalError> {
        let colormap = Colormap {
            image: IndexedImage::new(palette.len(), 34usize),
            dark_range,
            invuln_range,
            falloff,
            exponent,
            dark_level,
            black_distance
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
    fn populate(mut self, palette: &Palette) -> Result<Self, PaletteRetrievalError> {
        let _ = (0..32).into_iter().try_for_each(|n| {
            let mut row = palette.create_own_indexed_image();
            let mut dark_row = row.clone();
            let black_row = IndexedImage::new(*row.get_width(), *row.get_height());
            let mut row_image = palette.apply_transform(
                &mut row,
                Transform::Darken {
                    amount: Colormap::calculate_gradient(n, &self.falloff, &self.exponent),
                    range: RangeSelector::Own,
                },
            )?;
            let black_mask = palette.make_mask(
                &row,
                MaskType::Step {
                    lightness: self.black_distance,
                },
            )?;
            let dark_mask = palette.make_mask(
                &row,
                MaskType::Step {
                    lightness: self.dark_level,
                },
            )?;
            let dark_image = palette.apply_transform(
                &mut dark_row,
                Transform::Darken {
                    amount: Colormap::calculate_gradient(n, &self.falloff, &self.exponent),
                    range: RangeSelector::NamedOverride {
                        selector_field: RangeField::DarkRange,
                        fallback_range: self.dark_range.clone(),
                    },
                },
            )?;

            row_image = row_image
                .combine(dark_image, dark_mask)
                .combine(black_row, black_mask);

            self.image.blit_row(n, row_image.get_colors());
            Ok::<(), PaletteRetrievalError>(())
        });
        let row = palette.apply_transform(
            &mut palette.create_own_indexed_image(),
            Transform::Invert {
                range: RangeSelector::Named {
                    range: self.invuln_range.clone(),
                },
            },
        )?;
        self.image.blit_row(32, row.get_colors());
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

    pub fn save(self, palette: &Palette, path: PathBuf) {
        palette.save_image(&self.image, path);
    }
}
