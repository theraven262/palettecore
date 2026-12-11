use std::fmt;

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
    InvalidDefinition { problems: Vec<String> },
}

#[derive(Debug)]
pub enum MappingError {
    ReadError { inner: String },
    InvalidMapping { path: String, problems: Vec<String> },
    /// The mapping does not assign a target to this source range
    Unmapped { name: PaletteRangeName },
}

#[derive(Debug)]
pub enum ImageError {
    LoadError {
        path: String,
        inner: String,
    },
    SaveError {
        path: String,
        inner: String,
    },
    DimensionMismatch {
        operation: &'static str,
        expected: (usize, usize),
        found: (usize, usize),
    },
    RowOutOfBounds {
        row: usize,
        height: usize,
    },
}

pub enum PaletteError {
    Retrieval { inner: PaletteRetrievalError },
    Construction { inner: PaletteConstructionError },
    Mapping { inner: MappingError },
    Image { inner: ImageError },
}

fn write_problems(f: &mut fmt::Formatter<'_>, problems: &[String]) -> fmt::Result {
    problems
        .iter()
        .try_for_each(|problem| write!(f, "\n  - {problem}"))
}

impl fmt::Display for PaletteRetrievalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PaletteRetrievalError::Color { index } => {
                write!(f, "palette has no color at index {index}")
            }
            PaletteRetrievalError::Range {
                name: Some(name), ..
            } => write!(f, "no range named \"{name}\""),
            PaletteRetrievalError::Range {
                index: Some(index),
                ..
            } => write!(f, "index {index} belongs to no range"),
            PaletteRetrievalError::Range { .. } => write!(f, "range lookup failed"),
        }
    }
}

impl fmt::Display for PaletteConstructionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PaletteConstructionError::DefinitionPathError { inner } => {
                write!(f, "cannot read range definitions {inner}")
            }
            PaletteConstructionError::DefinitionReadError { inner } => {
                write!(f, "cannot parse range definitions {inner}")
            }
            PaletteConstructionError::InvalidDefinition { problems } => {
                write!(f, "invalid range definitions:")?;
                write_problems(f, problems)
            }
        }
    }
}

impl fmt::Display for MappingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MappingError::ReadError { inner } => write!(f, "cannot read mapping {inner}"),
            MappingError::InvalidMapping { path, problems } => {
                match path.is_empty() {
                    true => write!(f, "invalid mapping:")?,
                    false => write!(f, "invalid mapping {path}:")?,
                }
                write_problems(f, problems)
            }
            MappingError::Unmapped { name } => {
                write!(f, "mapping assigns no target to range \"{name}\"")
            }
        }
    }
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImageError::LoadError { path, inner } => write!(f, "cannot load image {path}: {inner}"),
            ImageError::SaveError { path, inner } => write!(f, "cannot save image {path}: {inner}"),
            ImageError::DimensionMismatch {
                operation,
                expected,
                found,
            } => write!(
                f,
                "{operation}: expected {}x{}, found {}x{}",
                expected.0, expected.1, found.0, found.1
            ),
            ImageError::RowOutOfBounds { row, height } => {
                write!(f, "row {row} is outside an image of height {height}")
            }
        }
    }
}

impl fmt::Display for PaletteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PaletteError::Retrieval { inner } => inner.fmt(f),
            PaletteError::Construction { inner } => inner.fmt(f),
            PaletteError::Mapping { inner } => inner.fmt(f),
            PaletteError::Image { inner } => inner.fmt(f),
        }
    }
}

/// Shows the readable message, so `main` returning a PaletteError prints it
impl fmt::Debug for PaletteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl std::error::Error for PaletteError {}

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

impl From<MappingError> for PaletteError {
    fn from(value: MappingError) -> Self {
        PaletteError::Mapping { inner: value }
    }
}

impl From<ImageError> for PaletteError {
    fn from(value: ImageError) -> Self {
        PaletteError::Image { inner: value }
    }
}
