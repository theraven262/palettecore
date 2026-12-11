//! Doom WAD files: a header, the lumps' data and a directory of named
//! lumps. Read and written with the standard library only, so the tools
//! can work on WADs directly.
//!
//! Layout, all integers little-endian i32:
//! - header, 12 bytes: `IWAD` or `PWAD`, the number of lumps, the offset of
//!   the directory;
//! - the lumps' data;
//! - the directory, 16 bytes per lump: offset, size, name in 8 bytes of
//!   ASCII padded with zeros.

mod lumps;

use std::fmt;
use std::fs;
use std::path::Path;

pub use lumps::{
    COLORMAP_COLUMNS, PALETTE_COLORS, PLAYPAL_PALETTES, create_colormap, create_playpal, read_colormap, read_playpal,
};

const HEADER_SIZE: usize = 12;
const ENTRY_SIZE: usize = 16;
/// The longest lump name
pub const NAME_LENGTH: usize = 8;

#[derive(Debug, PartialEq)]
pub enum WadError {
    Io { path: String, inner: String },
    /// The bytes are not a WAD as described, or a lump is not as its
    /// format requires
    Invalid { inner: String },
    /// A lump name longer than 8 characters or not printable ASCII
    Name { name: String },
}

impl fmt::Display for WadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WadError::Io { path, inner } => write!(f, "{path}: {inner}"),
            WadError::Invalid { inner } => write!(f, "{inner}"),
            WadError::Name { name } => write!(
                f,
                "lump name {name:?} must be at most {NAME_LENGTH} characters of printable ASCII"
            ),
        }
    }
}

impl std::error::Error for WadError {}

fn fail(inner: String) -> WadError {
    WadError::Invalid { inner }
}

/// Whether the game's own data (IWAD) or a patch over it (PWAD)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WadKind {
    Iwad,
    Pwad,
}

/// A named piece of data; markers such as `F_START` have no data
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lump {
    name: String,
    pub data: Vec<u8>,
}

impl Lump {
    /// A lump named `name`, which must be at most 8 characters of printable
    /// ASCII; its case is kept
    pub fn new(name: &str, data: Vec<u8>) -> Result<Self, WadError> {
        let printable = name.bytes().all(|byte| byte.is_ascii_graphic());
        match printable && !name.is_empty() && name.len() <= NAME_LENGTH {
            true => Ok(Lump {
                name: name.to_string(),
                data,
            }),
            false => Err(WadError::Name { name: name.to_string() }),
        }
    }

    pub fn get_name(&self) -> &str {
        &self.name
    }
}

/// A WAD's lumps in their order, which matters: markers enclose groups of
/// lumps, and a later lump of a name replaces an earlier one
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wad {
    pub kind: WadKind,
    pub lumps: Vec<Lump>,
}

impl Wad {
    pub fn new(kind: WadKind) -> Self {
        Wad { kind, lumps: vec![] }
    }

    pub fn read(path: &Path) -> Result<Self, WadError> {
        let bytes = fs::read(path).map_err(|error| WadError::Io {
            path: path.display().to_string(),
            inner: error.to_string(),
        })?;
        Wad::read_bytes(&bytes).map_err(|error| match error {
            WadError::Invalid { inner } => fail(format!("{}: {inner}", path.display())),
            other => other,
        })
    }

    pub fn read_bytes(bytes: &[u8]) -> Result<Self, WadError> {
        let get_i32 = |at: usize| -> Option<i32> { Some(i32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?)) };
        let kind = match bytes.get(0..4) {
            Some(b"IWAD") => WadKind::Iwad,
            Some(b"PWAD") => WadKind::Pwad,
            _ => return Err(fail("not a WAD: it does not start with IWAD or PWAD".to_string())),
        };
        let (Some(count), Some(directory)) = (get_i32(4), get_i32(8)) else {
            return Err(fail("the header is cut short".to_string()));
        };
        let (Ok(count), Ok(directory)) = (usize::try_from(count), usize::try_from(directory)) else {
            return Err(fail(format!("the header gives {count} lumps from offset {directory}")));
        };
        let end = count
            .checked_mul(ENTRY_SIZE)
            .and_then(|size| size.checked_add(directory))
            .filter(|end| *end <= bytes.len());
        if end.is_none() {
            return Err(fail(format!(
                "the directory of {count} lumps at offset {directory} does not fit in {} bytes",
                bytes.len()
            )));
        }
        let mut lumps = Vec::with_capacity(count);
        for position in 0..count {
            let entry = directory + position * ENTRY_SIZE;
            let (Some(offset), Some(size)) = (get_i32(entry), get_i32(entry + 4)) else {
                return Err(fail(format!("directory entry {position} is cut short")));
            };
            let raw_name = &bytes[entry + 8..entry + ENTRY_SIZE];
            let name_end = raw_name.iter().position(|byte| *byte == 0).unwrap_or(NAME_LENGTH);
            let name = String::from_utf8_lossy(&raw_name[..name_end]).to_string();
            // Markers have no data, wherever their offset points
            let data = match size {
                0 => vec![],
                _ => usize::try_from(offset)
                    .ok()
                    .zip(usize::try_from(size).ok())
                    .and_then(|(offset, size)| bytes.get(offset..offset.checked_add(size)?))
                    .ok_or_else(|| fail(format!("lump {name} ({size} bytes at offset {offset}) lies outside the file")))?
                    .to_vec(),
            };
            lumps.push(Lump::new(&name, data)?);
        }
        Ok(Wad { kind, lumps })
    }

    pub fn write(&self, path: &Path) -> Result<(), WadError> {
        fs::write(path, self.create_bytes()?).map_err(|error| WadError::Io {
            path: path.display().to_string(),
            inner: error.to_string(),
        })
    }

    /// The file's bytes: the header, the lumps' data in order, then the
    /// directory
    pub fn create_bytes(&self) -> Result<Vec<u8>, WadError> {
        let size: usize = self.lumps.iter().map(|lump| lump.data.len()).sum();
        let directory = HEADER_SIZE + size;
        let too_large = || fail(format!("{} lumps of {size} bytes in all are too large for a WAD", self.lumps.len()));
        let to_i32 = |value: usize| i32::try_from(value).map_err(|_| too_large());
        to_i32(directory + self.lumps.len() * ENTRY_SIZE)?;
        let mut bytes = Vec::with_capacity(directory + self.lumps.len() * ENTRY_SIZE);
        bytes.extend_from_slice(match self.kind {
            WadKind::Iwad => b"IWAD",
            WadKind::Pwad => b"PWAD",
        });
        bytes.extend_from_slice(&to_i32(self.lumps.len())?.to_le_bytes());
        bytes.extend_from_slice(&to_i32(directory)?.to_le_bytes());
        for lump in &self.lumps {
            bytes.extend_from_slice(&lump.data);
        }
        let mut offset = HEADER_SIZE;
        for lump in &self.lumps {
            bytes.extend_from_slice(&to_i32(offset)?.to_le_bytes());
            bytes.extend_from_slice(&to_i32(lump.data.len())?.to_le_bytes());
            let mut name = [0u8; NAME_LENGTH];
            name[..lump.name.len()].copy_from_slice(lump.name.as_bytes());
            bytes.extend_from_slice(&name);
            offset += lump.data.len();
        }
        Ok(bytes)
    }

    /// The lump the game would use for `name`: the last of that name, case
    /// ignored
    pub fn get_lump(&self, name: &str) -> Option<&Lump> {
        self.lumps.iter().rev().find(|lump| lump.name.eq_ignore_ascii_case(name))
    }

    pub fn add_lump(&mut self, lump: Lump) {
        self.lumps.push(lump);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_example() -> Wad {
        let mut wad = Wad::new(WadKind::Pwad);
        wad.add_lump(Lump::new("PLAYPAL", vec![1, 2, 3]).unwrap());
        wad.add_lump(Lump::new("F_START", vec![]).unwrap());
        wad.add_lump(Lump::new("COLORMAP", vec![9; 5]).unwrap());
        wad
    }

    #[test]
    fn written_bytes_follow_the_layout() {
        let bytes = create_example().create_bytes().unwrap();
        let mut expected: Vec<u8> = b"PWAD".to_vec();
        expected.extend([3, 0, 0, 0, 20, 0, 0, 0]);
        expected.extend([1, 2, 3, 9, 9, 9, 9, 9]);
        expected.extend([12, 0, 0, 0, 3, 0, 0, 0]);
        expected.extend(b"PLAYPAL\0");
        expected.extend([15, 0, 0, 0, 0, 0, 0, 0]);
        expected.extend(b"F_START\0");
        expected.extend([15, 0, 0, 0, 5, 0, 0, 0]);
        expected.extend(b"COLORMAP");
        assert_eq!(bytes, expected);
    }

    #[test]
    fn written_wads_read_back_unchanged() {
        let wad = create_example();
        assert_eq!(Wad::read_bytes(&wad.create_bytes().unwrap()), Ok(wad.clone()));
        let path = std::env::temp_dir().join(format!("palettecore-wad-{}.wad", std::process::id()));
        wad.write(&path).unwrap();
        let read = Wad::read(&path);
        fs::remove_file(&path).unwrap();
        assert_eq!(read, Ok(wad));
    }

    #[test]
    fn the_last_lump_of_a_name_wins() {
        let mut wad = create_example();
        wad.add_lump(Lump::new("PlayPal", vec![7]).unwrap());
        assert_eq!(wad.get_lump("playpal").unwrap().data, [7]);
        assert!(wad.get_lump("TEXTURE1").is_none());
    }

    #[test]
    fn broken_wads_and_names_are_refused() {
        assert!(Lump::new("TOOLONGNAME", vec![]).is_err());
        assert!(Lump::new("", vec![]).is_err());
        assert!(Lump::new("A B", vec![]).is_err());
        assert!(Wad::read_bytes(b"ZWAD\0\0\0\0\0\0\0\0").is_err());
        assert!(Wad::read_bytes(b"PWAD\x01\0\0\0").is_err());
        let mut bytes = create_example().create_bytes().unwrap();
        // The first lump's size reaching past the end
        bytes[24] = 200;
        assert!(Wad::read_bytes(&bytes).is_err());
        // The directory reaching past the end
        let mut bytes = create_example().create_bytes().unwrap();
        bytes[4] = 9;
        assert!(Wad::read_bytes(&bytes).is_err());
    }
}
