//! Writing edited colors out. Kept apart from the editing itself so other
//! formats, such as Doom's PLAYPAL, can be added beside PNG.

use std::path::Path;

use crate::color::ConvertibleColor;
use crate::error::{ImageError, PaletteError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaletteFormat {
    /// An image of the colors, laid out as `width` by `height`; RGB unless a
    /// color is translucent
    Png { width: usize, height: usize },
}

/// Writes colors rounded to 8-bit sRGB, as the editor shows them
pub fn save_colors(colors: &[ConvertibleColor], format: PaletteFormat, path: &Path) -> Result<(), PaletteError> {
    let fail = |inner: String| -> PaletteError {
        ImageError::SaveError {
            path: path.display().to_string(),
            inner,
        }
        .into()
    };
    match format {
        PaletteFormat::Png { width, height } => {
            if width * height != colors.len() {
                return Err(fail(format!(
                    "{} colors do not fill a {width}x{height} image",
                    colors.len()
                )));
            }
            let rgba: Vec<[u8; 4]> = colors.iter().map(ConvertibleColor::get_rgba8).collect();
            let (width, height) = (width as u32, height as u32);
            let saved = match rgba.iter().all(|color| color[3] == 255) {
                true => image::RgbImage::from_raw(width, height, rgba.iter().flat_map(|color| [color[0], color[1], color[2]]).collect())
                    .map(|image| image.save(path)),
                false => image::RgbaImage::from_raw(width, height, rgba.concat()).map(|image| image.save(path)),
            };
            match saved {
                Some(Ok(())) => Ok(()),
                Some(Err(error)) => Err(fail(error.to_string())),
                None => Err(fail("the colors do not fit the image".to_string())),
            }
        }
    }
}
