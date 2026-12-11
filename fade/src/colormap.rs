use std::collections::HashMap;

use palettecore::color_palette::{IndexedImage, Palette, PaletteError, PaletteIndex, Pixel, RangeId};

use palettecore::color::ConvertibleColor;

use crate::settings::{ResolvedFade, ResolvedTarget};

/// Rows from full brightness towards darkness
pub const FADE_ROWS: usize = 32;
/// The row of the invulnerability effect
pub const INVULN_ROW: usize = FADE_ROWS;
/// The fade rows, the invulnerability row and a row of index 0
pub const ROWS: usize = FADE_ROWS + 2;

/// What one palette index becomes in one row of a colormap, and why
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cell {
    /// The perceived lightness aimed for: darkened in the fade rows,
    /// inverted in the invulnerability row, 0 in the last row
    pub lightness: f32,
    /// The stop below which `lightness` lies, which chose `index`
    pub stop: Option<(f32, ResolvedTarget)>,
    /// The range `index` was looked up in; None when a stop or the last
    /// row gives an index directly
    pub range: Option<RangeId>,
    pub index: PaletteIndex,
    /// In a fog map, the share of the fog color mixed in and the index
    /// before; None where there is no fog
    pub fog: Option<(f32, PaletteIndex)>,
}

/// Every cell of a Doom-style colormap, row by row: one column per palette
/// index and `ROWS` rows. `fades` holds the settings of every range of
/// `palette`; with `fog`, the cells of a fog map
pub fn create_cells(palette: &Palette, fades: &HashMap<RangeId, ResolvedFade>, fog: bool) -> Vec<Cell> {
    let own = palette.create_own_indexed_image();
    let pixels = own.get_pixels();
    (0..ROWS)
        .flat_map(|row| {
            pixels.iter().map(move |pixel| {
                let fade = &fades[&pixel.get_range()];
                let cell = create_cell(palette, fade, pixel, row);
                match fog {
                    true => apply_fog(palette, fade, cell, row),
                    false => cell,
                }
            })
        })
        .collect()
}

/// The cell as fog changes it: from the fog's start row on, its color mixed
/// towards the fog color and replaced by the nearest color of the whole
/// palette. The invulnerability row and the last row have no fog
pub fn apply_fog(palette: &Palette, fade: &ResolvedFade, cell: Cell, row: usize) -> Cell {
    let Some(fog) = fade.fog.filter(|_| row < FADE_ROWS) else {
        return cell;
    };
    let amount = fog.get_amount(row);
    if amount <= 0f32 {
        return cell;
    }
    let mixed = palette.get_color(cell.index).mix(&ConvertibleColor::from(fog.color), amount);
    Cell {
        index: palette.quantise(mixed),
        fog: Some((amount, cell.index)),
        ..cell
    }
}

/// What `pixel`, a color of the palette as `create_own_indexed_image` gives
/// it, becomes in `row` without fog; `fade` holds the settings of its range
pub fn create_cell(palette: &Palette, fade: &ResolvedFade, pixel: &Pixel, row: usize) -> Cell {
    let quantise = |range: RangeId, lightness: f32, stop| Cell {
        lightness,
        stop,
        range: Some(range),
        index: get_quantised(palette, pixel, range, lightness),
        fog: None,
    };
    match row {
        0..FADE_ROWS => {
            let lightness = pixel.get_real_lightness() * (1f32 - fade.falloff.get_amount(row));
            match fade.get_stop(lightness) {
                Some((at, ResolvedTarget::Index(index))) => Cell {
                    lightness,
                    stop: Some((at, ResolvedTarget::Index(index))),
                    range: None,
                    index,
                    fog: None,
                },
                Some((at, ResolvedTarget::Range(range))) => {
                    quantise(range, lightness, Some((at, ResolvedTarget::Range(range))))
                }
                None => quantise(pixel.get_range(), lightness, None),
            }
        }
        INVULN_ROW => quantise(fade.invuln_range, 100f32 - pixel.get_real_lightness(), None),
        // Index 0 is black in the palettes of the games colormaps are made for
        _ => Cell {
            lightness: 0f32,
            stop: None,
            range: None,
            index: PaletteIndex::default(),
            fog: None,
        },
    }
}

/// The colormap as an image of palette indices; with `fog`, the fog map
pub fn create_colormap(
    palette: &Palette,
    fades: &HashMap<RangeId, ResolvedFade>,
    fog: bool,
) -> Result<IndexedImage, PaletteError> {
    let indices: Vec<Option<PaletteIndex>> =
        create_cells(palette, fades, fog).iter().map(|cell| Some(cell.index)).collect();
    palette.create_indexed_image(palette.len(), ROWS, &indices)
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
    use crate::settings::{Falloff, FadeSettings, ResolvedTarget};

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
        let indices = create_colormap(palette, &fades, false).unwrap().get_indices();
        indices.chunks(8).map(|row| row.iter().map(|index| index.get_position()).collect()).collect()
    }

    #[test]
    fn ranges_override_the_defaults() {
        let palette = create_palette();
        let red = palette.get_range_id(&"Red".into()).unwrap();
        let gray = palette.get_range_id(&"Gray".into()).unwrap();
        let fades = FadeSettings::read(
            r#"(
                default: (
                    falloff: Gamma(exponent: 0.5),
                    invuln_range: "Gray",
                    stops: [(at: 10, to: Index(0)), (at: 30, to: Range("Red"))],
                ),
                ranges: {"Red": (falloff: Fullbright, stops: [(at: 20, to: Range("Gray"))])},
            )"#,
        )
        .unwrap()
        .resolve(&palette)
        .unwrap();
        assert_eq!(fades[&gray].falloff, Falloff::Gamma { exponent: 0.5 });
        assert_eq!(fades[&gray].invuln_range, gray);
        assert_eq!(
            fades[&gray].stops,
            [(10f32, ResolvedTarget::Index(PaletteIndex::default())), (30f32, ResolvedTarget::Range(red))]
        );
        assert_eq!(fades[&red].falloff, Falloff::Fullbright);
        assert_eq!(fades[&red].invuln_range, gray);
        // A range's stops replace the default stops as a whole
        assert_eq!(fades[&red].stops, [(20f32, ResolvedTarget::Range(gray))]);
    }

    #[test]
    fn the_lowest_stop_above_the_lightness_decides() {
        let palette = create_palette();
        let fades = FadeSettings::read(r#"(default: (stops: [(at: 50, to: Range("Red")), (at: 10, to: Index(7))]))"#)
            .unwrap()
            .resolve(&palette)
            .unwrap();
        let fade = &fades[&palette.get_range_id(&"Gray".into()).unwrap()];
        let red = palette.get_range_id(&"Red".into()).unwrap();
        assert_eq!(fade.get_stop(60f32), None);
        assert_eq!(fade.get_stop(50f32), None);
        assert_eq!(fade.get_stop(49f32), Some((50f32, ResolvedTarget::Range(red))));
        assert_eq!(fade.get_stop(9f32), Some((10f32, ResolvedTarget::Index(PaletteIndex::from(7usize)))));
    }

    #[test]
    fn problems_are_reported_with_their_place() {
        let palette = create_palette();
        let problems = FadeSettings::read(
            r#"(
                default: (stops: [(at: 20, to: Range("Blue")), (at: 20, to: Index(8))]),
                ranges: {"Green": (), "Red": (falloff: Light(exponent: 0), invuln_range: "Nope")},
            )"#,
        )
        .unwrap()
        .resolve(&palette)
        .unwrap_err();
        assert_eq!(
            problems,
            [
                "default: stop at 20: no range named \"Blue\"",
                "default: stop at 20: index 8 is outside the palette's 8 colors",
                "default: two stops at 20",
                "ranges: no range named \"Green\"",
                "range \"Red\": invuln_range: no range named \"Nope\"",
                "range \"Red\": falloff exponent 0 is not above 0",
            ]
        );
    }

    #[test]
    fn fullbright_keeps_every_row_as_the_first() {
        let palette = create_palette();
        let rows = get_rows(&palette, r#"(ranges: {"Red": (falloff: Fullbright)})"#);
        assert!(rows[..FADE_ROWS].iter().all(|row| row[4..] == [4, 5, 6, 7]));
        assert_eq!(rows[FADE_ROWS - 1][..4], [0, 0, 0, 0]);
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
    fn stops_apply_per_range_from_the_first_row() {
        let palette = create_palette();
        let rows = get_rows(
            &palette,
            r#"(ranges: {
                "Red": (stops: [(at: 1000, to: Range("Gray"))], invuln_range: "Gray"),
                "Gray": (stops: [(at: 1000, to: Index(5))]),
            })"#,
        );
        // Every color is below the stops from the first row on
        for row in &rows[..FADE_ROWS] {
            assert_eq!(row[..4], [5, 5, 5, 5]);
            assert!(row[4..].iter().all(|index| *index < 4), "{row:?}");
        }
        assert!(rows[FADE_ROWS][4..].iter().all(|index| *index < 4));
    }

    #[test]
    fn fog_mixes_colors_from_its_start_row_on() {
        let palette = create_palette();
        let source = r#"(
            default: (fog: Fog(color: (l: 0.5, c: 0.15, h: 25), start: 10, end: 20, curve: Linear)),
            ranges: {"Gray": (fog: Off)},
        )"#;
        let fades = FadeSettings::read(source).unwrap().resolve(&palette).unwrap();
        let plain = create_cells(&palette, &fades, false);
        let fogged = create_cells(&palette, &fades, true);
        let get = |cells: &[Cell], row: usize, index: usize| cells[row * 8 + index];
        // Before the start row and in the gray range, nothing changes
        for row in 0..=10 {
            for index in 0..8 {
                assert_eq!(get(&fogged, row, index).index, get(&plain, row, index).index);
            }
        }
        for row in 0..ROWS {
            for index in 0..4 {
                assert_eq!(get(&fogged, row, index), get(&plain, row, index), "row {row}");
            }
        }
        // From the end row on, every red is the color nearest to the fog
        let nearest = palette.quantise(ConvertibleColor::from(palettecore::color::OklchColor { l: 0.5, c: 0.15, h: 25f32 }));
        for row in 20..FADE_ROWS {
            for index in 4..8 {
                let cell = get(&fogged, row, index);
                assert_eq!(cell.index, nearest, "row {row}");
                assert_eq!(cell.fog.map(|(amount, _)| amount), Some(1f32));
            }
        }
        assert_eq!(get(&fogged, 15, 4).fog.map(|(amount, _)| amount), Some(0.5f32));
        // The invulnerability and last rows have no fog
        for row in [INVULN_ROW, ROWS - 1] {
            for index in 0..8 {
                assert_eq!(get(&fogged, row, index), get(&plain, row, index));
            }
        }
    }

    #[test]
    fn bad_fog_is_reported() {
        let palette = create_palette();
        let problems = FadeSettings::read(
            r#"(default: (fog: Fog(color: (l: 2, c: 0.1, h: 0), start: 20, end: 10, curve: Gamma(exponent: 0))))"#,
        )
        .unwrap()
        .resolve(&palette)
        .unwrap_err();
        assert_eq!(problems.len(), 3, "{problems:?}");
    }
}
