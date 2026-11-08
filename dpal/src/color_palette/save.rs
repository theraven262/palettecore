use image::{DynamicImage, Rgba, Rgba32FImage};
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;

use super::Palette;
use crate::error::{ImageError, PaletteError};
use crate::indexed_image::IndexedImage;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    /// 8-bit RGBA PNG (or whatever the extension asks for)
    Rgba,
    /// Paletted PNG keeping the palette indices; needs an opaque image and
    /// at most 256 palette colors
    Indexed,
    /// Indexed when possible, RGBA otherwise
    Auto,
}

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
            .map_err(|error| fail_save(path, error.to_string()))
    }

    /// The palette's colors as opaque 8-bit RGBA, by index
    pub fn get_rgba8_colors(&self) -> Vec<[u8; 4]> {
        let mut palette_image = Rgba32FImage::new(self.len() as u32, 1);
        for position in 0..self.len() {
            if let Ok(color) = self.get_color_of_index(&position.into()) {
                palette_image.put_pixel(position as u32, 0, color.into());
            }
        }
        DynamicImage::from(palette_image)
            .into_rgba8()
            .pixels()
            .map(|pixel| pixel.0)
            .collect()
    }

    /// 8-bit RGBA bytes of `image`, row by row, for display
    pub fn create_rgba8(&self, image: &IndexedImage) -> Vec<u8> {
        let colors = self.get_rgba8_colors();
        image
            .pixels
            .iter()
            .flat_map(|pixel| {
                let [red, green, blue, _] = colors[pixel.index.get_position()];
                let alpha = (pixel.alpha.clamp(0f32, 1f32) * 255f32).round() as u8;
                [red, green, blue, alpha]
            })
            .collect()
    }

    /// Saves in `format`, returning the format actually written
    pub fn save_image_as(
        &self,
        image: &IndexedImage,
        path: &Path,
        format: ImageFormat,
    ) -> Result<ImageFormat, PaletteError> {
        let problem = self.check_indexed_output(image);
        match (format, problem) {
            (ImageFormat::Rgba, _) | (ImageFormat::Auto, Some(_)) => {
                self.save_image(image, path)?;
                Ok(ImageFormat::Rgba)
            }
            (ImageFormat::Indexed, Some(problem)) => Err(fail_save(path, problem)),
            (ImageFormat::Indexed | ImageFormat::Auto, None) => {
                self.save_indexed_image(image, path)?;
                Ok(ImageFormat::Indexed)
            }
        }
    }

    fn check_indexed_output(&self, image: &IndexedImage) -> Option<String> {
        if self.len() > 256 {
            return Some(format!(
                "indexed PNG holds at most 256 colors, the palette has {}",
                self.len()
            ));
        }
        image
            .pixels
            .iter()
            .any(|pixel| pixel.alpha < 1f32)
            .then(|| "indexed PNG output needs an image without transparency".to_string())
    }

    fn save_indexed_image(&self, image: &IndexedImage, path: &Path) -> Result<(), PaletteError> {
        let mut palette_image = Rgba32FImage::new(self.len() as u32, 1);
        for position in 0..self.len() {
            let color: Rgba<f32> = self.get_color_of_index(&position.into())?.into();
            palette_image.put_pixel(position as u32, 0, color);
        }
        let palette_bytes: Vec<u8> = DynamicImage::from(palette_image)
            .into_rgb8()
            .into_raw();
        let indices: Vec<u8> = image
            .pixels
            .iter()
            .map(|pixel| pixel.index.get_position() as u8)
            .collect();

        let file = File::create(path).map_err(|error| fail_save(path, error.to_string()))?;
        let mut encoder =
            png::Encoder::new(BufWriter::new(file), image.width as u32, image.height as u32);
        encoder.set_color(png::ColorType::Indexed);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_palette(palette_bytes);
        encoder
            .write_header()
            .and_then(|mut writer| writer.write_image_data(&indices))
            .map_err(|error| fail_save(path, error.to_string()))
    }

    pub fn save_self(&self, path: &Path) -> Result<(), PaletteError> {
        self.save_image(&self.create_own_indexed_image(), path)
    }
}

fn fail_save(path: &Path, inner: String) -> PaletteError {
    ImageError::SaveError {
        path: path.display().to_string(),
        inner,
    }
    .into()
}
