//! Captures: two screenshots of the same frame, taken with WADs that make
//! the game show each pixel's palette index in one and its colormap row in
//! the other, so the scene can be rebuilt with any palette and colormap.
//!
//! Both WADs hold one palette, index i as red (i mod 16)·17 and green
//! (i div 16)·17: neighbouring values lie 17 apart, so small distortions
//! in the game's output still decode. The index WAD's colormaps leave
//! every index as it is; the light WAD's map every index of row r to
//! index r.

use palettecore::wad::{
    COLORMAP_COLUMNS, Lump, PALETTE_COLORS, PLAYPAL_PALETTES, Wad, WadError, WadKind, create_colormap, create_playpal,
};

use crate::colormap::ROWS;

const GRID_STEP: usize = 17;
/// How far a captured color may lie from the grid and still decode
pub const TOLERANCE: u8 = 8;

/// The color showing `value` (0 to 255)
pub fn encode(value: u8) -> [u8; 3] {
    let value = value as usize;
    [((value % 16) * GRID_STEP) as u8, ((value / 16) * GRID_STEP) as u8, 0]
}

/// The value a captured color shows, if it lies close enough to the grid
pub fn decode([red, green, blue]: [u8; 3]) -> Option<usize> {
    let snap = |value: u8| {
        let step = (value as usize + GRID_STEP / 2) / GRID_STEP;
        (value.abs_diff((step * GRID_STEP) as u8) <= TOLERANCE).then_some(step)
    };
    match blue <= TOLERANCE {
        true => Some(snap(red)? + 16 * snap(green)?),
        false => None,
    }
}

/// The index WAD and the light WAD. Every palette of PLAYPAL is the same,
/// so damage and pickup flashes change nothing; FOGMAP, Hexen's colormap
/// for fog, matches COLORMAP and other games ignore it
pub fn create_capture_wads() -> Result<(Wad, Wad), WadError> {
    let palette: [[u8; 3]; PALETTE_COLORS] = std::array::from_fn(|index| encode(index as u8));
    let playpal = create_playpal(&[palette; PLAYPAL_PALETTES]);
    let identity: [u8; COLORMAP_COLUMNS] = std::array::from_fn(|index| index as u8);
    let index_rows = create_colormap(&[identity; ROWS]);
    let light_rows: Vec<[u8; COLORMAP_COLUMNS]> = (0..ROWS).map(|row| [row as u8; COLORMAP_COLUMNS]).collect();
    let light_rows = create_colormap(&light_rows);
    let create = |colormap: &Vec<u8>| -> Result<Wad, WadError> {
        let mut wad = Wad::new(WadKind::Pwad);
        wad.add_lump(Lump::new("PLAYPAL", playpal.clone())?);
        wad.add_lump(Lump::new("COLORMAP", colormap.clone())?);
        wad.add_lump(Lump::new("FOGMAP", colormap.clone())?);
        Ok(wad)
    };
    Ok((create(&index_rows)?, create(&light_rows)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use palettecore::wad::{read_colormap, read_playpal};

    #[test]
    fn colors_decode_with_some_distortion() {
        assert_eq!(decode([0, 0, 0]), Some(0));
        assert_eq!(decode([255, 255, 0]), Some(255));
        assert_eq!(decode([5 * 17 + 1, 3 * 17 - 1, 1]), Some(5 + 16 * 3));
        assert_eq!(decode([5 * 17 + 8, 0, 0]), Some(5));
        assert_eq!(decode([5 * 17 + 9, 0, 0]), Some(6));
        assert_eq!(decode([0, 0, 40]), None);
        // Every value survives the distortion seen from dsda-doom, which
        // adds 1 to dark channels
        for value in 0..=255u8 {
            let [red, green, blue] = encode(value);
            assert_eq!(decode([red, green, blue]), Some(value as usize));
            assert_eq!(decode([red.saturating_add(1), green.saturating_add(1), blue + 1]), Some(value as usize));
        }
    }

    #[test]
    fn capture_wads_hold_the_encoding() {
        let (index, light) = create_capture_wads().unwrap();
        for wad in [&index, &light] {
            let palettes = read_playpal(&wad.get_lump("PLAYPAL").unwrap().data).unwrap();
            assert_eq!(palettes.len(), PLAYPAL_PALETTES);
            assert_eq!(palettes[13][200], [8 * 17, 12 * 17, 0]);
            assert_eq!(wad.get_lump("FOGMAP").unwrap().data, wad.get_lump("COLORMAP").unwrap().data);
        }
        let index_rows = read_colormap(&index.get_lump("COLORMAP").unwrap().data).unwrap();
        let light_rows = read_colormap(&light.get_lump("COLORMAP").unwrap().data).unwrap();
        assert_eq!(index_rows.len(), ROWS);
        assert_eq!(index_rows[20][77], 77);
        assert_eq!(light_rows[20][77], 20);
    }
}
