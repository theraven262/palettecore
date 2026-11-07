use ron::de::SpannedError;

use crate::color_palette::{PaletteIndex, PaletteRangeName};

#[derive(Debug)]
pub enum PaletteRetrievalError {
    Color {
        index: PaletteIndex,
    },
    Range {
        name: Option<PaletteRangeName>,
        index: Option<PaletteIndex>,
    },
}

#[derive(Debug)]
pub enum PaletteConstructionError {
    DefinitionPathError { inner: String },
    DefinitionReadError { inner: String },
}

#[derive(Debug)]
pub enum PaletteError {
    Retrieval { inner: PaletteRetrievalError },
    Construction { inner: PaletteConstructionError },
}

impl From<std::io::Error> for PaletteConstructionError {
    fn from(value: std::io::Error) -> Self {
        PaletteConstructionError::DefinitionPathError {
            inner: value.to_string(),
        }
    }
}

impl From<SpannedError> for PaletteConstructionError {
    fn from(value: SpannedError) -> Self {
        PaletteConstructionError::DefinitionPathError {
            inner: value.to_string(),
        }
    }
}

impl From<PaletteRetrievalError> for PaletteError {
    fn from(value: PaletteRetrievalError) -> Self {
        PaletteError::Retrieval { inner: value }
    }
}

impl From<PaletteConstructionError> for PaletteError {
    fn from(value: PaletteConstructionError) -> Self {
        PaletteError::Construction { inner: value }
    }
}
