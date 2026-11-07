use serde::Deserialize;
use std::ops::{Not, RangeInclusive};

use super::Palette;
use crate::color::ConvertibleColor;
use crate::error::PaletteRetrievalError;

/// Per-range field which can override the target range of a transform
#[derive(Debug, Clone, Copy)]
pub enum RangeField {
    DarkRange,
}

pub enum RangeSelector {
    Own,
    Named { range: PaletteRangeName },
    /// Uses the range named in `selector_field` of each color's own range,
    /// or `fallback_range` when that range does not set it
    NamedOverride {
        selector_field: RangeField,
        fallback_range: PaletteRangeName,
    },
}

#[derive(Debug, Clone, Default, Hash, PartialEq, PartialOrd)]
pub struct PaletteIndex {
    inner: u32,
}

#[derive(Debug, Clone, Hash, PartialEq)]
pub struct PaletteRangeName {
    pub(crate) inner: String,
}

#[derive(Debug, Clone)]
pub struct PaletteRange {
    /// Colors that belong to this range
    colors: Vec<RangeInclusive<PaletteIndex>>,
    /// Colors which are allowed in extending a range towards black
    darker: Option<Vec<RangeInclusive<PaletteIndex>>>,
    /// Colors which are allowed in extending a range towards white
    lighter: Option<Vec<RangeInclusive<PaletteIndex>>>,
    /// Range used instead of the global dark range
    dark_name: Option<PaletteRangeName>,
}

#[derive(Debug, Deserialize)]
pub struct StoredRange {
    pub(crate) name: String,
    colors: Vec<Vec<u32>>,
    darker: Option<Vec<Vec<u32>>>,
    lighter: Option<Vec<Vec<u32>>>,
    dark_name: Option<String>,
}

impl From<u32> for PaletteIndex {
    fn from(value: u32) -> Self {
        PaletteIndex { inner: value }
    }
}

impl From<PaletteIndex> for usize {
    fn from(value: PaletteIndex) -> Self {
        value.inner as usize
    }
}

impl From<usize> for PaletteIndex {
    fn from(value: usize) -> Self {
        PaletteIndex {
            inner: value as u32,
        }
    }
}

impl From<String> for PaletteRangeName {
    fn from(value: String) -> Self {
        PaletteRangeName { inner: value }
    }
}

impl Eq for PaletteIndex {}
impl Eq for PaletteRangeName {}

impl From<&StoredRange> for PaletteRange {
    fn from(stored_range: &StoredRange) -> Self {
        let colors = stored_range
            .colors
            .iter()
            .map(|color_range| RangeInclusive::new(color_range[0].into(), color_range[1].into()))
            .collect();

        let darker = match &stored_range.darker {
            Some(add) => Some(
                add.iter()
                    .map(|color_range| {
                        RangeInclusive::new(color_range[0].into(), color_range[1].into())
                    })
                    .collect(),
            ),
            None => Option::None,
        };

        let lighter = match &stored_range.lighter {
            Some(add) => Some(
                add.iter()
                    .map(|color_range| {
                        RangeInclusive::new(color_range[0].into(), color_range[1].into())
                    })
                    .collect(),
            ),
            None => Option::None,
        };

        PaletteRange {
            colors,
            darker,
            lighter,
            dark_name: stored_range.dark_name.clone().map(PaletteRangeName::from),
        }
    }
}

impl Palette {
    pub fn get_range_by_name(
        &self,
        range_name: &PaletteRangeName,
    ) -> Result<&PaletteRange, PaletteRetrievalError> {
        match self.ranges.get(range_name) {
            Some(range) => Ok(range),
            None => Err(PaletteRetrievalError::Range {
                name: Some(range_name.clone()),
                index: None,
            }),
        }
    }

    pub(super) fn get_range_of_index(
        &self,
        index: &PaletteIndex,
    ) -> Result<&PaletteRangeName, PaletteRetrievalError> {
        match self
            .ranges
            .iter()
            .filter(|&(_, range)| {
                range
                    .colors
                    .iter()
                    .filter(|&subrange| subrange.contains(index))
                    .collect::<Vec<&RangeInclusive<PaletteIndex>>>()
                    .is_empty()
                    .not()
            })
            .collect::<Vec<(&PaletteRangeName, &PaletteRange)>>()
            .first()
        {
            Some(range) => Ok(range.0),
            None => Err(PaletteRetrievalError::Range {
                name: None,
                index: Some(index.clone()),
            }),
        }
    }

    /// Picks the range named by `field` in the index's own range,
    /// falling back to `fallback` when there is no field or it is unset
    pub(super) fn resolve_target_range<'a>(
        &'a self,
        index: &PaletteIndex,
        fallback: &'a PaletteRangeName,
        field: Option<RangeField>,
    ) -> Result<&'a PaletteRangeName, PaletteRetrievalError> {
        let Some(field) = field else {
            return Ok(fallback);
        };
        let own_range = self.get_range_by_name(self.get_range_of_index(index)?)?;
        let selected = match field {
            RangeField::DarkRange => own_range.dark_name.as_ref(),
        };
        Ok(selected.unwrap_or(fallback))
    }

    fn get_colors_in_subrange(
        &self,
        range: &RangeInclusive<PaletteIndex>,
    ) -> Vec<(PaletteIndex, ConvertibleColor)> {
        let mut colors = self.colors.clone();
        colors.retain(|k, _| range.contains(k));
        colors
            .iter()
            .map(|(index, color)| (index.clone(), ConvertibleColor::from(*color)))
            .collect()
    }

    pub(super) fn get_colors_in_range(
        &self,
        range: &PaletteRangeName,
    ) -> Result<Vec<(PaletteIndex, ConvertibleColor)>, PaletteRetrievalError> {
        let mut colors: Vec<(PaletteIndex, ConvertibleColor)> = self
            .get_range_by_name(range)?
            .colors
            .iter()
            .map(|subrange| self.get_colors_in_subrange(subrange))
            .flatten()
            .collect();
        let mut darker = match &self.get_range_by_name(range)?.darker {
            Some(dcolors) => dcolors
                .iter()
                .map(|subrange| self.get_colors_in_subrange(subrange))
                .flatten()
                .collect(),
            None => vec![],
        };
        let mut lighter = match &self.get_range_by_name(range)?.lighter {
            Some(lcolors) => lcolors
                .iter()
                .map(|subrange| self.get_colors_in_subrange(subrange))
                .flatten()
                .collect(),
            None => vec![],
        };
        colors.append(&mut darker);
        colors.append(&mut lighter);
        Ok(colors)
    }

    fn get_core_colors_in_range(
        &self,
        range: &PaletteRangeName,
    ) -> Result<Vec<(PaletteIndex, ConvertibleColor)>, PaletteRetrievalError> {
        let colors: Vec<(PaletteIndex, ConvertibleColor)> = self
            .get_range_by_name(range)?
            .colors
            .iter()
            .map(|subrange| self.get_colors_in_subrange(subrange))
            .flatten()
            .collect();
        Ok(colors)
    }

    fn get_colorset(
        &self,
        index: &PaletteIndex,
    ) -> Result<Vec<(PaletteIndex, ConvertibleColor)>, PaletteRetrievalError> {
        let range = self.get_range_of_index(&index)?;
        let colors: Vec<(PaletteIndex, ConvertibleColor)> = self.get_colors_in_range(range)?;
        Ok(colors)
    }
}
