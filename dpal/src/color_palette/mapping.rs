use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use super::{Mask, MaskType, Palette, PaletteRangeName};
use crate::color::ConvertibleColor;
use crate::error::PaletteRetrievalError;
use crate::indexed_image::IndexedImage;

pub struct PaletteMapping {
    mapping: HashMap<PaletteRangeName, PaletteRangeName>,
}

impl PaletteMapping {
    fn get_target_range(
        &self,
        source: &PaletteRangeName,
    ) -> Result<&PaletteRangeName, PaletteRetrievalError> {
        self.mapping
            .get(source)
            .ok_or(PaletteRetrievalError::Range {
                name: Some(source.clone()),
                index: None,
            })
    }
    pub fn new(path: PathBuf) -> Self {
        let mapping_raw: Vec<(String, String)> =
            ron::from_str(&fs::read_to_string(path).unwrap()).unwrap();
        let mut mapping = HashMap::new();
        for (source, target) in mapping_raw {
            mapping.insert(source.into(), target.into());
        }
        PaletteMapping { mapping }
    }
}

impl Palette {
    pub fn transform_into(
        mut self,
        mapping: PaletteMapping,
        target_palette: Palette,
    ) -> Result<Self, PaletteRetrievalError> {
        let mut new_colors = self.colors.clone();

        _ = self.colors.iter().try_for_each(|(index, color)| {
            let range = self.get_range_of_index(index)?;
            let target_range = mapping.get_target_range(range)?;
            println!("Mapping {} to {}", &range.inner, &target_range.inner);
            _ = new_colors.insert(
                index.clone(),
                target_palette
                    .get_color_of_index(
                        &target_palette
                            .quantise_in_range(target_range, ConvertibleColor::from(*color))?,
                    )?
                    .into(),
            );

            Ok::<(), PaletteRetrievalError>(())
        });
        self.colors = new_colors;
        Ok(self)
    }

    pub fn remap_image(&self, image: &mut IndexedImage, mapping: PaletteMapping) {
        let mut masks: Vec<Mask> = vec![];
        let _ = mapping
            .mapping
            .iter()
            .enumerate()
            .try_for_each(|(position, (source, _))| {
                let mask = self.make_mask(
                    image,
                    MaskType::Range {
                        range: source.clone(),
                    },
                )?;
                masks.insert(position, mask);
                Ok::<(), PaletteRetrievalError>(())
            });
        mapping
            .mapping
            .iter()
            .enumerate()
            .for_each(|(position, (_, target))| {
                let mask = masks.get(position).unwrap();
                mask.inner.iter().enumerate().for_each(|(index, mask)| {
                    let color = self
                        .get_color_of_index(image.colors.get(index).unwrap())
                        .unwrap();
                    if mask == &true {
                        image.colors[index] = self.quantise_in_range(target, color).unwrap();
                    }
                });
            });
    }
}
