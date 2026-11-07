use image::{DynamicImage, Rgba, Rgba32FImage};
use std::path::Path;

use super::Palette;
use crate::error::{ImageError, PaletteError};
use crate::indexed_image::IndexedImage;

impl Palette {
    pub fn save_image(&self, image: &IndexedImage, path: &Path) -> Result<(), PaletteError> {
        let mut result_img = Rgba32FImage::new(image.width as u32, image.height as u32);
        for (position, pixel) in image.pixels.iter().enumerate() {
            let color: Rgba<f32> = self
                .get_color_of_index(&pixel.index)?
                .set_alpha(&pixel.alpha)
                .into();
            result_img.put_pixel(
                (position % image.width) as u32,
                (position / image.width) as u32,
                color,
            );
        }
        DynamicImage::from(result_img)
            .into_rgba8()
            .save(path)
            .map_err(|error| {
                ImageError::SaveError {
                    path: path.display().to_string(),
                    inner: error.to_string(),
                }
                .into()
            })
    }

    pub fn save_self(&self, path: &Path) -> Result<(), PaletteError> {
        self.save_image(&self.create_own_indexed_image(), path)
    }
}
