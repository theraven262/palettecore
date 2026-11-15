use std::path::Path;

use image::{ImageReader, Rgba32FImage};

use crate::color::ConvertibleColor;
use crate::error::{ImageError, PaletteError};

pub struct LoadedImage {
    pub(crate) image: Rgba32FImage,
}

impl LoadedImage {
    pub fn load(path: &Path) -> Result<Self, PaletteError> {
        let fail = |inner: String| ImageError::LoadError {
            path: path.display().to_string(),
            inner,
        };
        let image = ImageReader::open(path)
            .map_err(|error| fail(error.to_string()))?
            .decode()
            .map_err(|error| fail(error.to_string()))?
            .into_rgba32f();
        Ok(LoadedImage { image })
    }

    pub fn get_width(&self) -> usize {
        self.image.width() as usize
    }

    pub fn get_height(&self) -> usize {
        self.image.height() as usize
    }

    /// Every pixel's color, row by row: a palette image's colors by index
    pub fn get_colors(&self) -> Vec<ConvertibleColor> {
        self.image.pixels().map(|color| ConvertibleColor::from(*color)).collect()
    }
}
