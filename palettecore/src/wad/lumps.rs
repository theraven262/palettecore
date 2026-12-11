//! Lump formats: PLAYPAL (palettes) and COLORMAP (light tables)

use super::{WadError, fail};

/// Colors of each palette in PLAYPAL, and columns of each COLORMAP row
pub const PALETTE_COLORS: usize = 256;
pub const COLORMAP_COLUMNS: usize = PALETTE_COLORS;
/// Palettes in Doom's PLAYPAL: the normal one, then tints for damage,
/// pickups and the radiation suit
pub const PLAYPAL_PALETTES: usize = 14;

/// The palettes of a PLAYPAL lump: 256 colors of 3 bytes each, as many
/// palettes as the lump holds
pub fn read_playpal(data: &[u8]) -> Result<Vec<[[u8; 3]; PALETTE_COLORS]>, WadError> {
    let size = PALETTE_COLORS * 3;
    if data.is_empty() || !data.len().is_multiple_of(size) {
        return Err(fail(format!(
            "PLAYPAL of {} bytes is not a whole number of {size}-byte palettes",
            data.len()
        )));
    }
    Ok(data
        .chunks_exact(size)
        .map(|palette| std::array::from_fn(|index| [palette[index * 3], palette[index * 3 + 1], palette[index * 3 + 2]]))
        .collect())
}

pub fn create_playpal(palettes: &[[[u8; 3]; PALETTE_COLORS]]) -> Vec<u8> {
    palettes.iter().flatten().flatten().copied().collect()
}

/// The rows of a COLORMAP lump (also FOGMAP): 256 palette indices each
pub fn read_colormap(data: &[u8]) -> Result<Vec<[u8; COLORMAP_COLUMNS]>, WadError> {
    if data.is_empty() || !data.len().is_multiple_of(COLORMAP_COLUMNS) {
        return Err(fail(format!(
            "COLORMAP of {} bytes is not a whole number of {COLORMAP_COLUMNS}-byte rows",
            data.len()
        )));
    }
    Ok(data.as_chunks::<COLORMAP_COLUMNS>().0.to_vec())
}

pub fn create_colormap(rows: &[[u8; COLORMAP_COLUMNS]]) -> Vec<u8> {
    rows.iter().flatten().copied().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn playpal_reads_back() {
        let palettes: Vec<[[u8; 3]; PALETTE_COLORS]> = (0..2u8)
            .map(|palette| std::array::from_fn(|index| [index as u8, palette, 255 - index as u8]))
            .collect();
        let data = create_playpal(&palettes);
        assert_eq!(data.len(), 2 * 768);
        assert_eq!(&data[768..774], [0, 1, 255, 1, 1, 254]);
        assert_eq!(read_playpal(&data), Ok(palettes));
        assert!(read_playpal(&data[1..]).is_err());
        assert!(read_playpal(&[]).is_err());
    }

    #[test]
    fn colormap_reads_back() {
        let rows: Vec<[u8; COLORMAP_COLUMNS]> = (0..34u8).map(|row| [row; COLORMAP_COLUMNS]).collect();
        let data = create_colormap(&rows);
        assert_eq!(data.len(), 34 * 256);
        assert_eq!(data[256 * 5 + 17], 5);
        assert_eq!(read_colormap(&data), Ok(rows));
        assert!(read_colormap(&data[..100]).is_err());
    }
}
