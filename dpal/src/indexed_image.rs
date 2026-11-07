use crate::color::ConvertibleColor;
use crate::color_palette::{Mask, PaletteIndex};

#[derive(Debug, Clone)]
pub struct IndexedImage {
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) colors: Vec<PaletteIndex>,
    pub(crate) real_colors: Vec<ConvertibleColor>,
    pub(crate) alpha: Vec<f32>,
}

pub enum Elements {
    Ascending,
    Descending,
    Constant { value: PaletteIndex },
}

impl IndexedImage {
    pub fn new(width: usize, height: usize) -> Self {
        IndexedImage {
            width,
            height,
            colors: vec![PaletteIndex::default(); width * height],
            real_colors: vec![ConvertibleColor::default(); width * height],
            alpha: vec![1.0f32; width * height],
        }
    }
    pub(crate) fn fill(&mut self, colors: Vec<PaletteIndex>) {
        self.colors = colors;
    }
    pub(crate) fn fill_real(&mut self, colors: Vec<ConvertibleColor>) {
        self.real_colors = colors;
    }
    pub fn get_colors(&self) -> Vec<PaletteIndex> {
        self.colors.clone()
    }
    pub fn get_real_colors(&self) -> Vec<ConvertibleColor> {
        self.real_colors.clone()
    }
    pub fn get_width(&self) -> &usize {
        &self.width
    }
    pub fn get_height(&self) -> &usize {
        &self.height
    }
    pub fn blit_row(&mut self, rownum: usize, row: Vec<PaletteIndex>) {
        (rownum * self.width..(rownum + 1usize) * self.width)
            .into_iter()
            .enumerate()
            .for_each(|(spos, tpos)| self.colors[tpos] = row[spos].clone())
    }
    pub fn combine(mut self, other: IndexedImage, mask: Mask) -> Self {
        let other_colors = other.get_colors();
        self.colors
            .iter_mut()
            .enumerate()
            .for_each(|(position, index)| match mask.get(position) {
                true => *index = other_colors[position].clone(),
                false => (),
            });
        self
    }
}
