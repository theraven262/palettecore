//! Ordered dithering: shades of gray resolved to a mask by a fixed pattern

use palettecore::color_palette::{IndexedImage, Mask};

use super::format::DitherPattern;

/// Position of a pixel in the order a `size`×`size` Bayer matrix sets its
/// pixels, from 0 to size² − 1; `size` is a power of two
fn get_bayer_rank(size: usize, x: usize, y: usize) -> usize {
    if size == 1 {
        return 0;
    }
    let half = size / 2;
    // Each quarter repeats the smaller matrix, offset in the order of the
    // 2×2 one: top left, bottom right, top right, bottom left
    let quarter = [[0, 2], [3, 1]][(y / half) % 2][(x / half) % 2];
    4 * get_bayer_rank(half, x % half, y % half) + quarter
}

/// Lightness, from 0 to 1, above which a pixel at (x, y) is set
pub fn get_threshold(pattern: DitherPattern, x: i64, y: i64) -> f32 {
    let size = pattern.get_size();
    let rank = get_bayer_rank(size, x.rem_euclid(size as i64) as usize, y.rem_euclid(size as i64) as usize);
    (rank as f32 + 0.5) / (size * size) as f32
}

/// Set where the image is lighter than the pattern's threshold, so the share
/// of set pixels follows the lightness; transparent pixels are not set
pub fn create_dither_mask(image: &IndexedImage, pattern: DitherPattern, offset: (i64, i64)) -> Mask {
    let width = image.get_width();
    let values = image
        .get_pixels()
        .iter()
        .enumerate()
        .map(|(position, pixel)| {
            let (x, y) = ((position % width) as i64, (position / width) as i64);
            pixel.get_alpha() > 0f32
                && pixel.get_real_lightness() / 100f32 > get_threshold(pattern, x - offset.0, y - offset.1)
        })
        .collect();
    Mask::create_from_values(width, image.get_height(), values).expect("one value per pixel")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bayer_matrices_order_every_pixel_once() {
        let first_rows: Vec<usize> = (0..4).map(|x| get_bayer_rank(4, x, 0)).collect();
        assert_eq!(first_rows, [0, 8, 2, 10]);
        for size in [4, 8] {
            let mut ranks: Vec<usize> = (0..size * size).map(|i| get_bayer_rank(size, i % size, i / size)).collect();
            ranks.sort_unstable();
            assert_eq!(ranks, (0..size * size).collect::<Vec<_>>());
        }
    }

    #[test]
    fn thresholds_repeat_and_shift() {
        let pattern = DitherPattern::Bayer8;
        assert_eq!(get_threshold(pattern, 3, 5), get_threshold(pattern, 11, -3));
        // Half gray sets half of every pattern
        let set = (0..64).filter(|i| 0.5 > get_threshold(pattern, i % 8, i / 8)).count();
        assert_eq!(set, 32);
    }
}
