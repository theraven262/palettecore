use egui::{Pos2, Rect, Sense, Vec2};

use crate::swatch::{Numbers, Swatch, paint_numbers};

/// Columns of a palette grid
pub const COLUMNS: usize = 16;

/// Where a palette grid was drawn, for marks over it and the pointer
pub struct PaletteGrid {
    pub rect: Rect,
    /// Width and height of one color
    pub cell: f32,
    pub len: usize,
    pub response: egui::Response,
}

impl PaletteGrid {
    pub fn get_cell(&self, index: usize) -> Rect {
        let (column, row) = ((index % COLUMNS) as f32, (index / COLUMNS) as f32);
        Rect::from_min_size(self.rect.min + Vec2::new(column, row) * self.cell, Vec2::splat(self.cell))
    }

    pub fn get_index(&self, position: Pos2) -> Option<usize> {
        let offset = (position - self.rect.min) / self.cell;
        let index = offset.y.floor() as usize * COLUMNS + offset.x.floor() as usize;
        (self.rect.contains(position) && index < self.len).then_some(index)
    }

    pub fn get_hovered(&self) -> Option<usize> {
        self.response.hover_pos().and_then(|position| self.get_index(position))
    }
}

/// The colors in rows of 16, as wide as there is room for between 16 and
/// `max_cell` pixels a color, with the numbers asked for
pub fn show_palette_grid(
    ui: &mut egui::Ui,
    swatches: &[Swatch],
    numbers: Numbers,
    sense: Sense,
    max_cell: f32,
) -> PaletteGrid {
    let len = swatches.len();
    let rows = len.div_ceil(COLUMNS);
    let cell = (ui.available_width() / COLUMNS as f32).floor().clamp(16f32, max_cell.max(16f32));
    let (rect, response) = ui.allocate_exact_size(Vec2::new(COLUMNS as f32, rows as f32) * cell, sense);
    let grid = PaletteGrid { rect, cell, len, response };
    let painter = ui.painter_at(rect);
    for (index, swatch) in swatches.iter().enumerate() {
        let cell_rect = grid.get_cell(index);
        painter.rect_filled(cell_rect, 0f32, swatch.color);
        paint_numbers(&painter, cell_rect, index, swatch, numbers);
    }
    grid
}
