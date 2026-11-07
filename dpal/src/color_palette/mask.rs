use super::RangeId;
use crate::indexed_image::IndexedImage;

#[derive(Debug, Clone)]
pub struct Mask {
    width: usize,
    height: usize,
    pub(crate) inner: Vec<bool>,
}

#[derive(Debug, Clone, Copy)]
pub enum MaskType {
    /// Pixels whose real lightness is below `lightness` (0..=1)
    Step { lightness: f32 },
    /// Pixels belonging to `range`
    Range { range: RangeId },
}

impl Mask {
    pub(crate) fn get(&self, position: usize) -> bool {
        self.inner[position]
    }
    pub fn get_width(&self) -> usize {
        self.width
    }
    pub fn get_height(&self) -> usize {
        self.height
    }
}

impl IndexedImage {
    pub fn make_mask(&self, mask_type: MaskType) -> Mask {
        let inner = self
            .pixels
            .iter()
            .map(|pixel| match mask_type {
                MaskType::Step { lightness } => pixel.real_lightness < lightness * 100f32,
                MaskType::Range { range } => pixel.range == range,
            })
            .collect();
        Mask {
            width: self.width,
            height: self.height,
            inner,
        }
    }
}
