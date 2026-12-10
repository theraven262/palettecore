//! Painted layers: per pixel a palette index, or nothing

use std::path::Path;

use image::{GrayAlphaImage, LumaA};

/// A painted layer. Image layers hold palette indices; mask layers hold
/// any value where the mask is set
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    width: usize,
    height: usize,
    values: Vec<Option<u8>>,
}

impl Layer {
    /// A layer with nothing painted
    pub fn create_empty(width: usize, height: usize) -> Layer {
        Layer {
            width,
            height,
            values: vec![None; width * height],
        }
    }

    /// Reads a layer written by `save`: gray is the value, alpha marks
    /// painted pixels
    pub fn load(path: &Path) -> Result<Layer, String> {
        let image = image::open(path)
            .map_err(|error| format!("cannot read layer {}: {error}", path.display()))?
            .into_luma_alpha8();
        Ok(Layer {
            width: image.width() as usize,
            height: image.height() as usize,
            values: image
                .pixels()
                .map(|LumaA([value, alpha])| (*alpha > 0).then_some(*value))
                .collect(),
        })
    }

    /// Writes the layer as a gray and alpha PNG, creating missing
    /// directories
    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
        }
        let image = GrayAlphaImage::from_fn(self.width as u32, self.height as u32, |x, y| {
            match self.get(x as usize, y as usize) {
                Some(value) => LumaA([value, 255]),
                None => LumaA([0, 0]),
            }
        });
        image
            .save(path)
            .map_err(|error| format!("cannot write layer {}: {error}", path.display()))
    }

    pub fn get_width(&self) -> usize {
        self.width
    }

    pub fn get_height(&self) -> usize {
        self.height
    }

    /// Values row by row
    pub fn get_values(&self) -> &[Option<u8>] {
        &self.values
    }

    pub fn get(&self, x: usize, y: usize) -> Option<u8> {
        match x < self.width && y < self.height {
            true => self.values[y * self.width + x],
            false => None,
        }
    }

    /// Paints or erases (None) one pixel; outside the layer nothing happens
    pub fn set(&mut self, x: usize, y: usize, value: Option<u8>) {
        if x < self.width && y < self.height {
            self.values[y * self.width + x] = value;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.values.iter().all(Option::is_none)
    }

    /// The layer on a `width`×`height` canvas from the top left corner,
    /// cut off or extended with unpainted pixels
    pub fn create_resized(&self, width: usize, height: usize) -> Layer {
        let mut resized = Layer::create_empty(width, height);
        for y in 0..height.min(self.height) {
            for x in 0..width.min(self.width) {
                resized.set(x, y, self.get(x, y));
            }
        }
        resized
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layers_survive_saving_and_resizing() {
        let mut layer = Layer::create_empty(3, 2);
        layer.set(0, 0, Some(0));
        layer.set(2, 1, Some(255));
        layer.set(9, 9, Some(7));
        let path = std::env::temp_dir().join(format!("recolor-layer-{}.png", std::process::id()));
        layer.save(&path).unwrap();
        assert_eq!(Layer::load(&path).unwrap(), layer);
        let resized = layer.create_resized(2, 3);
        assert_eq!(resized.get(0, 0), Some(0));
        assert_eq!(resized.get(1, 2), None);
        assert!(!resized.is_empty() && Layer::create_empty(2, 2).is_empty());
    }
}
