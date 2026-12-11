use std::collections::HashMap;

use palettecore::color_palette::{IndexedImage, Palette, PaletteError, PaletteIndex, Pixel, RangeId};

use crate::settings::ResolvedFade;

/// Rows from full brightness towards darkness
const FADE_ROWS: usize = 32;
/// The fade rows, the invulnerability row and a row of index 0
pub const ROWS: usize = FADE_ROWS + 2;

/// A Doom-style colormap: one column per palette index and `ROWS` rows,
/// each pixel the index that palette index becomes in that row. `fades`
/// holds the settings of every range of `palette`
pub fn create_colormap(
    palette: &Palette,
    fades: &HashMap<RangeId, ResolvedFade>,
) -> Result<IndexedImage, PaletteError> {
    let own = palette.create_own_indexed_image();
    let pixels = own.get_pixels();
    // Index 0 is black in the palettes of the games colormaps are made for
    let black = PaletteIndex::default();
    let mut indices = Vec::with_capacity(pixels.len() * ROWS);
    for row in 0..FADE_ROWS {
        indices.extend(pixels.iter().map(|pixel| {
            let fade = &fades[&pixel.get_range()];
            let lightness = pixel.get_real_lightness() * (1f32 - fade.falloff.get_amount(row));
            if lightness < fade.black_level {
                black
            } else if lightness < fade.dark_level {
                get_quantised(palette, pixel, fade.dark_range, lightness)
            } else {
                get_quantised(palette, pixel, pixel.get_range(), lightness)
            }
        }));
    }
    indices.extend(pixels.iter().map(|pixel| {
        let fade = &fades[&pixel.get_range()];
        get_quantised(palette, pixel, fade.invuln_range, 100f32 - pixel.get_real_lightness())
    }));
    indices.extend(std::iter::repeat_n(black, pixels.len()));
    let indices: Vec<Option<PaletteIndex>> = indices.into_iter().map(Some).collect();
    palette.create_indexed_image(pixels.len(), ROWS, &indices)
}

/// The member of `range` nearest to `lightness`; a color left unchanged
/// keeps its own index, as lightness operations do, since it may differ
/// from the member nearest in lightness
fn get_quantised(palette: &Palette, pixel: &Pixel, range: RangeId, lightness: f32) -> PaletteIndex {
    match lightness == pixel.get_real_lightness() && range == pixel.get_range() {
        true => pixel.get_index(),
        false => palette.quantise_in_range(range, lightness),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use palettecore::LoadedImage;

    use super::*;
    use crate::settings::{Falloff, FadeSettings};

    /// Two ranges of four colors each, darkest first: grays at 0-3, reds
    /// at 4-7
    fn create_palette() -> Palette {
        let colors: [[u8; 3]; 8] = [
            [0, 0, 0],
            [70, 70, 70],
            [150, 150, 150],
            [255, 255, 255],
            [60, 0, 0],
            [120, 10, 10],
            [190, 30, 30],
            [255, 90, 90],
        ];
        let pixels: Vec<u8> = colors.iter().flatten().copied().collect();
        let image_path = std::env::temp_dir().join(format!(
            "pal-fade-test-{}-{:?}.png",
            std::process::id(),
            std::thread::current().id()
        ));
        image::save_buffer(&image_path, &pixels, 8, 1, image::ExtendedColorType::Rgb8).unwrap();
        let ranges_path = image_path.with_extension("ranges");
        fs::write(&ranges_path, r#"[(name: "Gray", colors: [[0, 3]]), (name: "Red", colors: [[4, 7]])]"#).unwrap();
        let palette = Palette::new(LoadedImage::load(&image_path).unwrap(), &ranges_path).unwrap();
        fs::remove_file(&image_path).unwrap();
        fs::remove_file(&ranges_path).unwrap();
        palette
    }

    fn get_rows(palette: &Palette, source: &str) -> Vec<Vec<usize>> {
        let fades = FadeSettings::read(source).unwrap().resolve(palette).unwrap();
        let indices = create_colormap(palette, &fades).unwrap().get_indices();
        indices.chunks(8).map(|row| row.iter().map(|index| index.get_position()).collect()).collect()
    }

    #[test]
    fn ranges_override_the_defaults() {
        let palette = create_palette();
        let red = palette.get_range_id(&"Red".into()).unwrap();
        let gray = palette.get_range_id(&"Gray".into()).unwrap();
        let fades = FadeSettings::read(
            r#"(
                default: (falloff: Gamma(exponent: 0.5), invuln_range: "Gray", dark_level: 30),
                ranges: {"Red": (falloff: Linear, dark_range: "Gray", black_level: 10)},
            )"#,
        )
        .unwrap()
        .resolve(&palette)
        .unwrap();
        assert_eq!(fades[&gray].falloff, Falloff::Gamma { exponent: 0.5 });
        assert_eq!((fades[&gray].dark_range, fades[&gray].invuln_range), (gray, gray));
        assert_eq!((fades[&gray].dark_level, fades[&gray].black_level), (30f32, 0f32));
        assert_eq!(fades[&red].falloff, Falloff::Linear);
        assert_eq!((fades[&red].dark_range, fades[&red].invuln_range), (gray, gray));
        assert_eq!((fades[&red].dark_level, fades[&red].black_level), (30f32, 10f32));
    }

    #[test]
    fn ranges_fade_with_their_own_colors_by_default() {
        let palette = create_palette();
        let rows = get_rows(&palette, "()");
        assert_eq!(rows.len(), ROWS);
        assert_eq!(rows[0], [0, 1, 2, 3, 4, 5, 6, 7]);
        for row in &rows[..FADE_ROWS] {
            assert!(row[..4].iter().all(|index| *index < 4), "{row:?}");
            assert!(row[4..].iter().all(|index| *index >= 4), "{row:?}");
        }
        assert_eq!(rows[FADE_ROWS - 1], [0, 0, 0, 0, 4, 4, 4, 4]);
        // Inverted within the own range
        assert_eq!(rows[FADE_ROWS][..4], [3, 2, 1, 0]);
        assert_eq!(rows[FADE_ROWS + 1], [0; 8]);
    }

    #[test]
    fn dark_range_and_black_level_apply_per_range() {
        let palette = create_palette();
        let rows = get_rows(
            &palette,
            r#"(ranges: {"Red": (dark_range: "Gray", dark_level: 1000, invuln_range: "Gray"), "Gray": (black_level: 1000)})"#,
        );
        // Every gray is below the black level, every red below the dark
        // level from the first row on
        for row in &rows[..FADE_ROWS] {
            assert_eq!(row[..4], [0, 0, 0, 0]);
            assert!(row[4..].iter().all(|index| *index < 4), "{row:?}");
        }
        assert!(rows[FADE_ROWS][4..].iter().all(|index| *index < 4));
    }
}
