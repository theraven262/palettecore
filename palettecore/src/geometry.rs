use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};

use crate::error::{ImageError, PaletteError};
use crate::indexed_image::IndexedImage;

/// A scale factor as an exact fraction, so that factors such as 1/3
/// sample the same pixels however they are written
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "StoredFactor", into = "StoredFactor")]
pub struct ScaleFactor {
    numerator: u64,
    denominator: u64,
}

/// A factor as written: a whole number, a decimal, or text such as "2/3"
/// or "0.75"
#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum StoredFactor {
    Whole(u64),
    Decimal(f64),
    Text(String),
}

fn get_gcd(a: u64, b: u64) -> u64 {
    match b {
        0 => a,
        _ => get_gcd(b, a % b),
    }
}

impl ScaleFactor {
    /// `numerator / denominator`, reduced; None when either is zero
    pub fn new(numerator: u64, denominator: u64) -> Option<Self> {
        if numerator == 0 || denominator == 0 {
            return None;
        }
        let gcd = get_gcd(numerator, denominator);
        Some(ScaleFactor {
            numerator: numerator / gcd,
            denominator: denominator / gcd,
        })
    }

    pub fn create_whole(factor: u64) -> Option<Self> {
        ScaleFactor::new(factor, 1)
    }

    /// Length of `length` pixels scaled, rounded up so that a partly
    /// covered last cell is kept
    pub fn get_scaled_length(&self, length: usize) -> usize {
        (length as u64 * self.numerator).div_ceil(self.denominator) as usize
    }

    /// The source position that a scaled position samples
    fn get_source(&self, position: usize) -> usize {
        (position as u64 * self.denominator / self.numerator) as usize
    }
}

/// 1: the size unchanged
impl Default for ScaleFactor {
    fn default() -> Self {
        ScaleFactor {
            numerator: 1,
            denominator: 1,
        }
    }
}

impl FromStr for ScaleFactor {
    type Err = String;

    /// Reads "3", "2/3" or "0.75"
    fn from_str(text: &str) -> Result<Self, String> {
        let text = text.trim();
        let invalid = || format!("\"{text}\" is not a scale factor: write a whole number, a fraction such as 2/3, or a decimal such as 0.75");
        let parse = |part: &str| part.trim().parse::<u64>().map_err(|_| invalid());
        let factor = match text.split_once('/') {
            Some((numerator, denominator)) => ScaleFactor::new(parse(numerator)?, parse(denominator)?),
            None => match text.split_once('.') {
                Some((whole, decimals)) if decimals.len() <= 9 && decimals.chars().all(|digit| digit.is_ascii_digit()) => {
                    let scale = 10u64.pow(decimals.len() as u32);
                    let whole = match whole {
                        "" => 0,
                        whole => parse(whole)?,
                    };
                    let decimals = match decimals {
                        "" => 0,
                        decimals => parse(decimals)?,
                    };
                    ScaleFactor::new(whole * scale + decimals, scale)
                }
                Some(_) => None,
                None => ScaleFactor::create_whole(parse(text)?),
            },
        };
        factor.ok_or_else(invalid)
    }
}

impl fmt::Display for ScaleFactor {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.denominator {
            1 => write!(f, "{}", self.numerator),
            denominator => write!(f, "{}/{denominator}", self.numerator),
        }
    }
}

impl TryFrom<StoredFactor> for ScaleFactor {
    type Error = String;

    fn try_from(stored: StoredFactor) -> Result<Self, String> {
        match stored {
            StoredFactor::Whole(whole) => ScaleFactor::create_whole(whole).ok_or_else(|| "a scale factor of 0".to_string()),
            // Shortest text that reads back as the same number
            StoredFactor::Decimal(decimal) => format!("{decimal}").parse(),
            StoredFactor::Text(text) => text.parse(),
        }
    }
}

impl From<ScaleFactor> for StoredFactor {
    fn from(factor: ScaleFactor) -> Self {
        match factor.denominator {
            1 => StoredFactor::Whole(factor.numerator),
            _ => StoredFactor::Text(factor.to_string()),
        }
    }
}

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

    /// Scales by the nearest pixel: pixel (x, y) of the result is pixel
    /// (⌊x / x_factor⌋, ⌊y / y_factor⌋) of this image, so the sample grid
    /// starts at the top left corner. Sizes are rounded up
    pub fn scale(&self, x_factor: ScaleFactor, y_factor: ScaleFactor) -> IndexedImage {
        let width = x_factor.get_scaled_length(self.width);
        let height = y_factor.get_scaled_length(self.height);
        self.rearrange(width, height, |x, y| {
            y_factor.get_source(y) * self.width + x_factor.get_source(x)
        })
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
        let two = ScaleFactor::create_whole(2).unwrap();
        assert_eq!(get_layout(&image.scale(two, two)).2[..6], [0, 0, 1, 1, 2, 2]);
        assert!(image.crop(2, 0, 2, 2).is_err());
    }

    #[test]
    fn scales_by_fractions() {
        // 0 1 2
        // 3 4 5
        let image = create_numbered();
        let get = |text: &str| text.parse::<ScaleFactor>().unwrap();
        // Every other pixel, the last cell kept though partly covered
        assert_eq!(get_layout(&image.scale(get("1/2"), get("1"))), (2, 2, vec![0, 2, 3, 5]));
        assert_eq!(get_layout(&image.scale(get("0.5"), get("1/2"))), (2, 1, vec![0, 2]));
        // Stretched sideways only
        assert_eq!(get_layout(&image.scale(get("4/3"), get("1"))).2, vec![0, 0, 1, 2, 3, 3, 4, 5]);
        // 2/3 keeps 0, 1, 3, 4, 6, 7, ...
        let sources: Vec<usize> = (0..6).map(|x| get("2/3").get_source(x)).collect();
        assert_eq!(sources, vec![0, 1, 3, 4, 6, 7]);
        assert_eq!(get("2/3").get_scaled_length(64), 43);
        assert_eq!(get("2/3").get_scaled_length(63), 42);
    }

    #[test]
    fn factors_read_and_write_exactly() {
        assert_eq!("6/4".parse::<ScaleFactor>(), Ok(ScaleFactor::new(3, 2).unwrap()));
        assert_eq!(".75".parse::<ScaleFactor>(), Ok(ScaleFactor::new(3, 4).unwrap()));
        assert_eq!("2".parse::<ScaleFactor>().unwrap().to_string(), "2");
        for text in ["0", "1/0", "-1", "a", "1.5.2", "1e3"] {
            assert!(text.parse::<ScaleFactor>().is_err(), "{text}");
        }
        let read = |text: &str| ron::from_str::<ScaleFactor>(text).unwrap();
        assert_eq!(read("2"), ScaleFactor::create_whole(2).unwrap());
        assert_eq!(read("0.25"), ScaleFactor::new(1, 4).unwrap());
        assert_eq!(read("\"1/3\""), ScaleFactor::new(1, 3).unwrap());
        assert_eq!(ron::to_string(&read("\"2/6\"")).unwrap(), "\"1/3\"");
        assert_eq!(ron::to_string(&read("3")).unwrap(), "3");
        assert!(ron::from_str::<ScaleFactor>("0").is_err());
    }
}
