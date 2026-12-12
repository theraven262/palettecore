//! Writing colormaps and fog maps. A file's extension decides its format:
//! `.lmp` is the bare lump, `.wad` a PWAD holding the lump, anything else
//! an image.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use palettecore::indexed_image::IndexedImage;
use palettecore::color_palette::Palette;
use palettecore::wad::{COLORMAP_COLUMNS, Lump, Wad, WadKind, create_colormap};

/// The lump the games read the colormap from
pub const COLORMAP_LUMP: &str = "COLORMAP";
/// The lump Hexen reads the fog map from
pub const FOGMAP_LUMP: &str = "FOGMAP";

/// A colormap or fog map and where it goes
pub struct SavedMap {
    pub image: IndexedImage,
    pub path: PathBuf,
    /// The lump's name when written as a lump or into a WAD
    pub lump: &'static str,
}

#[derive(PartialEq)]
enum Format {
    Image,
    Lump,
    Wad,
}

fn get_format(path: &Path) -> Format {
    let extension = path.extension().map(|extension| extension.to_string_lossy().to_ascii_lowercase());
    match extension.as_deref() {
        Some("lmp") => Format::Lump,
        Some("wad") => Format::Wad,
        _ => Format::Image,
    }
}

/// Writes every map in its file's format; maps going to the same `.wad`
/// become lumps of one WAD, in the order given
pub fn save_maps(palette: &Palette, maps: &[SavedMap]) -> Result<(), String> {
    let mut wads: BTreeMap<&Path, Wad> = BTreeMap::new();
    for map in maps {
        match get_format(&map.path) {
            Format::Image => palette.save_image(&map.image, &map.path).map_err(|error| error.to_string())?,
            Format::Lump => {
                let data = create_lump_data(&map.image)?;
                std::fs::write(&map.path, data).map_err(|error| format!("{}: {error}", map.path.display()))?;
            }
            Format::Wad => {
                let lump = Lump::new(map.lump, create_lump_data(&map.image)?).map_err(|error| error.to_string())?;
                wads.entry(&map.path).or_insert_with(|| Wad::new(WadKind::Pwad)).add_lump(lump);
            }
        }
    }
    for (path, wad) in wads {
        wad.write(path).map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// The map's rows of palette indices, as a COLORMAP lump stores them
fn create_lump_data(image: &IndexedImage) -> Result<Vec<u8>, String> {
    if image.get_width() != COLORMAP_COLUMNS {
        return Err(format!(
            "a lump needs a palette of {COLORMAP_COLUMNS} colors; this one has {}",
            image.get_width()
        ));
    }
    let rows: Vec<[u8; COLORMAP_COLUMNS]> = image
        .get_indices()
        .chunks(COLORMAP_COLUMNS)
        .map(|row| std::array::from_fn(|column| usize::from(row[column]) as u8))
        .collect();
    Ok(create_colormap(&rows))
}

#[cfg(test)]
mod tests {
    use palettecore::LoadedImage;
    use palettecore::wad::read_colormap;

    use super::*;

    /// A palette of 256 grays and an image of 2 rows: the first the
    /// identity, the second every index shifted by one
    fn create_maps() -> (Palette, IndexedImage) {
        let pixels: Vec<u8> = (0..=255u8).flat_map(|gray| [gray, gray, gray]).collect();
        let directory = std::env::temp_dir().join(format!("pal-fade-output-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let image_path = directory.join("palette.png");
        image::save_buffer(&image_path, &pixels, 16, 16, image::ExtendedColorType::Rgb8).unwrap();
        let ranges_path = directory.join("palette.ranges");
        std::fs::write(&ranges_path, r#"[(name: "Gray", colors: [[0, 255]])]"#).unwrap();
        let palette = Palette::new(LoadedImage::load(&image_path).unwrap(), &ranges_path).unwrap();
        std::fs::remove_dir_all(&directory).unwrap();
        let indices: Vec<_> = (0..512usize).map(|position| Some(((position + position / 256) % 256).into())).collect();
        let image = palette.create_indexed_image(256, 2, &indices).unwrap();
        (palette, image)
    }

    #[test]
    fn maps_are_written_as_lumps_or_into_one_wad() {
        let (palette, image) = create_maps();
        let directory = std::env::temp_dir().join(format!("pal-fade-output-written-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let map = |path: &str, lump| SavedMap { image: image.clone(), path: directory.join(path), lump };
        save_maps(
            &palette,
            &[map("colormap.lmp", COLORMAP_LUMP), map("maps.wad", COLORMAP_LUMP), map("maps.wad", FOGMAP_LUMP)],
        )
        .unwrap();

        let lump = std::fs::read(directory.join("colormap.lmp")).unwrap();
        let rows = read_colormap(&lump).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0][7], 7);
        assert_eq!(rows[1][7], 8);
        assert_eq!(rows[1][255], 0);
        let wad = Wad::read(&directory.join("maps.wad")).unwrap();
        assert_eq!(wad.lumps.len(), 2);
        assert_eq!(wad.get_lump("COLORMAP").unwrap().data, lump);
        assert_eq!(wad.get_lump("FOGMAP").unwrap().data, lump);
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
