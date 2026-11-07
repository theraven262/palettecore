use crate::error::{ImageError, PaletteError};
use crate::indexed_image::IndexedImage;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Axis {
    /// Flips left and right
    Horizontal,
    /// Flips top and bottom
    Vertical,
}

impl IndexedImage {
    /// Builds a `width`×`height` image whose pixel (x, y) is taken from
    /// this image's position `locate(x, y)`
    fn rearrange(
        &self,
        width: usize,
        height: usize,
        locate: impl Fn(usize, usize) -> usize,
    ) -> IndexedImage {
        let pixels = (0..width * height)
            .map(|position| self.pixels[locate(position % width, position / width)])
            .collect();
        IndexedImage::create_from_pixels(width, height, pixels)
    }

    fn check_size(operation: &'static str, width: usize, height: usize) -> Result<(), PaletteError> {
        match width > 0 && height > 0 {
            true => Ok(()),
            false => Err(ImageError::DimensionMismatch {
                operation,
                expected: (1, 1),
                found: (width, height),
            }
            .into()),
        }
    }

    /// Repeats every pixel `factor` times in both directions
    pub fn scale_int(&self, factor: usize) -> Result<IndexedImage, PaletteError> {
        IndexedImage::check_size("scale_int", factor, factor)?;
        Ok(self.rearrange(self.width * factor, self.height * factor, |x, y| {
            (y / factor) * self.width + x / factor
        }))
    }

    pub fn crop(
        &self,
        x: usize,
        y: usize,
        width: usize,
        height: usize,
    ) -> Result<IndexedImage, PaletteError> {
        IndexedImage::check_size("crop", width, height)?;
        if x + width > self.width || y + height > self.height {
            return Err(ImageError::DimensionMismatch {
                operation: "crop",
                expected: (self.width, self.height),
                found: (x + width, y + height),
            }
            .into());
        }
        Ok(self.rearrange(width, height, |cx, cy| (y + cy) * self.width + x + cx))
    }

    /// Repeats the image over a `width`×`height` canvas, its top left
    /// corner at (offset_x, offset_y)
    pub fn tile(
        &self,
        width: usize,
        height: usize,
        offset_x: i64,
        offset_y: i64,
    ) -> Result<IndexedImage, PaletteError> {
        IndexedImage::check_size("tile", width, height)?;
        let (source_width, source_height) = (self.width as i64, self.height as i64);
        Ok(self.rearrange(width, height, |x, y| {
            let source_x = (x as i64 - offset_x).rem_euclid(source_width);
            let source_y = (y as i64 - offset_y).rem_euclid(source_height);
            (source_y * source_width + source_x) as usize
        }))
    }

    pub fn mirror(&self, axis: Axis) -> IndexedImage {
        let (width, height) = (self.width, self.height);
        self.rearrange(width, height, |x, y| match axis {
            Axis::Horizontal => y * width + (width - 1 - x),
            Axis::Vertical => (height - 1 - y) * width + x,
        })
    }

    /// Rotates clockwise by `quarter_turns` · 90°
    pub fn rotate(&self, quarter_turns: i32) -> IndexedImage {
        let (width, height) = (self.width, self.height);
        match quarter_turns.rem_euclid(4) {
            0 => self.clone(),
            1 => self.rearrange(height, width, |x, y| (height - 1 - x) * width + y),
            2 => self.rearrange(width, height, |x, y| {
                (height - 1 - y) * width + (width - 1 - x)
            }),
            _ => self.rearrange(height, width, |x, y| x * width + (width - 1 - y)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color_palette::{PaletteIndex, RangeSet, StoredRange};
    use crate::indexed_image::Pixel;

    /// 3×2 image whose pixels show indices 0..6 row by row
    fn create_numbered() -> IndexedImage {
        let stored: Vec<StoredRange> = ron::from_str(r#"[(name: "A", colors: [[0, 15]])]"#).unwrap();
        let ranges = RangeSet::create_from(&stored, 16).unwrap();
        let pixels = (0..6usize)
            .map(|position| Pixel {
                index: PaletteIndex::from(position),
                range: ranges.get_core_range(PaletteIndex::from(position)),
                real_lightness: 0f32,
                alpha: 1f32,
            })
            .collect();
        IndexedImage::create_from_pixels(3, 2, pixels)
    }

    fn get_layout(image: &IndexedImage) -> (usize, usize, Vec<usize>) {
        let indices = image.get_indices().iter().map(|index| index.get_position()).collect();
        (image.get_width(), image.get_height(), indices)
    }

    #[test]
    fn rearranges_pixels() {
        // 0 1 2
        // 3 4 5
        let image = create_numbered();
        assert_eq!(get_layout(&image.rotate(1)), (2, 3, vec![3, 0, 4, 1, 5, 2]));
        assert_eq!(get_layout(&image.rotate(2)), (3, 2, vec![5, 4, 3, 2, 1, 0]));
        assert_eq!(get_layout(&image.rotate(-1)), (2, 3, vec![2, 5, 1, 4, 0, 3]));
        assert_eq!(get_layout(&image.mirror(Axis::Horizontal)), (3, 2, vec![2, 1, 0, 5, 4, 3]));
        assert_eq!(get_layout(&image.mirror(Axis::Vertical)), (3, 2, vec![3, 4, 5, 0, 1, 2]));
        assert_eq!(get_layout(&image.crop(1, 0, 2, 2).unwrap()), (2, 2, vec![1, 2, 4, 5]));
        assert_eq!(get_layout(&image.tile(4, 1, 1, 0).unwrap()), (4, 1, vec![2, 0, 1, 2]));
        assert_eq!(
            get_layout(&image.scale_int(2).unwrap()).2[..6],
            [0, 0, 1, 1, 2, 2]
        );
        assert!(image.crop(2, 0, 2, 2).is_err());
    }
}
