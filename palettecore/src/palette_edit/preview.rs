//! Reading textures and screenshots as palette indices, to preview them with
//! edited colors

use std::collections::HashMap;
use std::fs::File;
use std::io::BufReader;
use std::path::Path;

use palette::color_difference::EuclideanDistance;

use crate::LoadedImage;
use crate::color::ConvertibleColor;
use crate::error::{ImageError, PaletteError};

/// How the indices of a preview image were found
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexSource {
    /// Stored in an indexed PNG whose palette matches, so exact even where
    /// the palette repeats a color
    Stored,
    /// Found by each pixel's color: the first index of an exactly matching
    /// color, or the nearest one for pixels that match none
    Matched,
}

/// An image as palette indices
#[derive(Debug, Clone)]
pub struct PreviewImage {
    pub width: usize,
    pub height: usize,
    /// Row by row; None is a fully transparent pixel
    pub indices: Vec<Option<usize>>,
    /// Pixels whose color is in no palette entry, shown with the nearest
    pub unmatched: Vec<bool>,
    pub source: IndexSource,
}

impl PreviewImage {
    pub fn get_unmatched_count(&self) -> usize {
        self.unmatched.iter().filter(|unmatched| **unmatched).count()
    }
}

/// Reads an image as indices of `palette`: the indices an indexed PNG
/// stores when its palette is this one, otherwise by color
pub fn read_preview_image(path: &Path, palette: &[ConvertibleColor]) -> Result<PreviewImage, PaletteError> {
    let rgba: Vec<[u8; 4]> = palette.iter().map(ConvertibleColor::get_rgba8).collect();
    if let Some(image) = read_stored_indices(path, &rgba) {
        return Ok(image);
    }
    let image = LoadedImage::load(path)?;
    if palette.is_empty() {
        return Err(ImageError::LoadError {
            path: path.display().to_string(),
            inner: "there is no palette to match its colors to".to_string(),
        }
        .into());
    }
    let mut exact: HashMap<[u8; 3], usize> = HashMap::new();
    for (index, [red, green, blue, _]) in rgba.iter().enumerate().rev() {
        exact.insert([*red, *green, *blue], index);
    }
    let mut nearest: HashMap<[u8; 3], usize> = HashMap::new();
    let mut get_nearest = |rgb: [u8; 3]| {
        *nearest.entry(rgb).or_insert_with(|| {
            let color = ConvertibleColor::from_rgba8([rgb[0], rgb[1], rgb[2], 255]).inner.color;
            palette
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| a.inner.color.distance(color).total_cmp(&b.inner.color.distance(color)))
                .map(|(index, _)| index)
                .unwrap_or(0)
        })
    };
    let pixels: Vec<(Option<usize>, bool)> = image
        .get_colors()
        .iter()
        .map(|color| {
            let [red, green, blue, alpha] = color.get_rgba8();
            match (alpha, exact.get(&[red, green, blue])) {
                (0, _) => (None, false),
                (_, Some(index)) => (Some(*index), false),
                (_, None) => (Some(get_nearest([red, green, blue])), true),
            }
        })
        .collect();
    Ok(PreviewImage {
        width: image.get_width(),
        height: image.get_height(),
        indices: pixels.iter().map(|(index, _)| *index).collect(),
        unmatched: pixels.iter().map(|(_, unmatched)| *unmatched).collect(),
        source: IndexSource::Matched,
    })
}

/// The indices of an 8-bit indexed PNG whose every palette entry is the
/// same color as in `palette`; None for any other file
fn read_stored_indices(path: &Path, palette: &[[u8; 4]]) -> Option<PreviewImage> {
    let file = File::open(path).ok()?;
    let mut decoder = png::Decoder::new(BufReader::new(file));
    decoder.set_transformations(png::Transformations::IDENTITY);
    let mut reader = decoder.read_info().ok()?;
    let info = reader.info();
    if info.color_type != png::ColorType::Indexed || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    let stored = info.palette.as_ref()?;
    let entries = stored.len() / 3;
    let same = entries <= palette.len()
        && stored
            .as_chunks::<3>()
            .0
            .iter()
            .zip(palette)
            .all(|(entry, color)| entry[..] == color[..3]);
    if !same {
        return None;
    }
    let transparency: Vec<u8> = info.trns.as_ref().map(|trns| trns.to_vec()).unwrap_or_default();
    let (width, height) = (info.width as usize, info.height as usize);
    let mut buffer = vec![0u8; reader.output_buffer_size()?];
    let frame = reader.next_frame(&mut buffer).ok()?;
    let mut indices = Vec::with_capacity(width * height);
    let mut unmatched = Vec::with_capacity(width * height);
    for row in buffer.chunks(frame.line_size).take(height) {
        for index in row.iter().take(width).map(|index| *index as usize) {
            let transparent = transparency.get(index) == Some(&0);
            // An index past the stored palette has no color of its own
            let outside = index >= entries;
            indices.push((!transparent && !outside).then_some(index));
            unmatched.push(outside);
        }
    }
    Some(PreviewImage {
        width,
        height,
        indices,
        unmatched,
        source: IndexSource::Stored,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::BufWriter;

    /// Black twice, then red
    fn get_palette() -> Vec<ConvertibleColor> {
        [[0, 0, 0, 255], [0, 0, 0, 255], [255, 0, 0, 255]]
            .into_iter()
            .map(ConvertibleColor::from_rgba8)
            .collect()
    }

    fn get_path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("palettecore-preview-{name}-{}.png", std::process::id()))
    }

    #[test]
    fn indexed_files_keep_their_indices() {
        let path = get_path("indexed");
        let file = File::create(&path).unwrap();
        let mut encoder = png::Encoder::new(BufWriter::new(file), 4, 1);
        encoder.set_color(png::ColorType::Indexed);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_palette(vec![0, 0, 0, 0, 0, 0, 255, 0, 0]);
        encoder.set_trns(vec![255, 0, 255]);
        encoder.write_header().unwrap().write_image_data(&[1, 0, 2, 1]).unwrap();
        let image = read_preview_image(&path, &get_palette());
        std::fs::remove_file(&path).unwrap();
        let image = image.unwrap();
        assert_eq!(image.source, IndexSource::Stored);
        // Index 1 repeats index 0's color, and is transparent here
        assert_eq!(image.indices, [None, Some(0), Some(2), None]);
        assert_eq!(image.get_unmatched_count(), 0);
    }

    #[test]
    fn other_files_match_colors() {
        let path = get_path("rgb");
        image::RgbaImage::from_raw(4, 1, vec![0, 0, 0, 255, 255, 0, 0, 255, 250, 10, 0, 255, 9, 9, 9, 0])
            .unwrap()
            .save(&path)
            .unwrap();
        let image = read_preview_image(&path, &get_palette());
        std::fs::remove_file(&path).unwrap();
        let image = image.unwrap();
        assert_eq!(image.source, IndexSource::Matched);
        // Repeated colors take their first index; near red is unmatched
        assert_eq!(image.indices, [Some(0), Some(2), Some(2), None]);
        assert_eq!(image.unmatched, [false, false, true, false]);
    }
}
