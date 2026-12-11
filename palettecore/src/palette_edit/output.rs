//! Writing edited colors out. Kept apart from the editing itself so other
//! formats, such as Doom's PLAYPAL, can be added beside PNG.

use std::path::Path;

use crate::color::ConvertibleColor;
use crate::error::{ImageError, PaletteError};
use crate::wad::{Lump, PALETTE_COLORS, Wad, WadError, WadKind, create_playpal};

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

/// Writes palettes as a PLAYPAL: in a new WAD of that one lump when the
/// path ends in `.wad`, otherwise as the bare lump. Every palette must have
/// 256 colors.
pub fn save_playpal(palettes: &[Vec<[u8; 3]>], path: &Path) -> Result<(), WadError> {
    let palettes: Vec<[[u8; 3]; PALETTE_COLORS]> = palettes
        .iter()
        .map(|palette| palette.as_slice().try_into())
        .collect::<Result<_, _>>()
        .map_err(|_| WadError::Invalid {
            inner: format!("a PLAYPAL needs palettes of {PALETTE_COLORS} colors"),
        })?;
    let data = create_playpal(&palettes);
    let is_wad = path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case("wad"));
    match is_wad {
        true => {
            let mut wad = Wad::new(WadKind::Pwad);
            wad.add_lump(Lump::new("PLAYPAL", data)?);
            wad.write(path)
        }
        false => std::fs::write(path, data).map_err(|error| WadError::Io {
            path: path.display().to_string(),
            inner: error.to_string(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playpals_are_written_bare_or_in_a_wad() {
        let palettes = vec![vec![[1u8, 2, 3]; PALETTE_COLORS]; 2];
        let directory = std::env::temp_dir();
        let lump = directory.join(format!("palettecore-playpal-{}.lmp", std::process::id()));
        let wad = directory.join(format!("palettecore-playpal-{}.WAD", std::process::id()));
        save_playpal(&palettes, &lump).unwrap();
        save_playpal(&palettes, &wad).unwrap();
        let bare = std::fs::read(&lump).unwrap();
        let read = Wad::read(&wad).unwrap();
        std::fs::remove_file(&lump).unwrap();
        std::fs::remove_file(&wad).unwrap();
        assert_eq!(bare.len(), 2 * 768);
        assert_eq!(read.get_lump("PLAYPAL").unwrap().data, bare);
        assert!(save_playpal(&[vec![[0, 0, 0]; 3]], &lump).is_err());
    }
}
