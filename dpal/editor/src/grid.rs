//! The palette as a grid of 16 columns, marking the selected range and
//! indices with problems

use eframe::egui::{self, Align2, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

use crate::app::{COLUMNS, ERROR_COLOR};
use crate::model::{Interaction, Mode, Model, Pick, Role, Tool};

/// A color's lightness and index over it, as the toggles ask; nothing on
/// cells too small to read
pub fn paint_numbers(painter: &egui::Painter, model: &Model, index: usize, cell: Rect) {
    let size = cell.width().min(cell.height());
    if size < 14f32 {
        return;
    }
    let text_color = model.get_text_color(index);
    // Centred whether or not the index is shown: the index ends a quarter
    // of the way down, above the lightness, which starts a third of the way
    if model.show_lightness {
        painter.text(
            cell.center(),
            Align2::CENTER_CENTER,
            format!("{:.0}", model.swatches[index].lightness),
            FontId::proportional((size * 0.34).max(8f32)),
            text_color,
        );
    }
    if model.show_indices {
        painter.text(
            cell.left_top() + Vec2::splat(2f32),
            Align2::LEFT_TOP,
            index.to_string(),
            FontId::proportional((size * 0.24).max(7f32)),
            text_color,
        );
    }
}

pub fn show_grid(ui: &mut egui::Ui, model: &Model) -> Interaction {
    let len = model.swatches.len();
    let rows = len.div_ceil(COLUMNS);
    let cell = (ui.available_width() / COLUMNS as f32).floor().clamp(16f32, 48f32);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(COLUMNS as f32, rows as f32) * cell, Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    let get_cell = |index: usize| {
        let (column, row) = ((index % COLUMNS) as f32, (index / COLUMNS) as f32);
        Rect::from_min_size(rect.min + Vec2::new(column, row) * cell, Vec2::splat(cell))
    };
    let selection = ui.visuals().selection.stroke.color;

    for index in 0..len {
        let cell_rect = get_cell(index);
        painter.rect_filled(cell_rect, 0f32, model.swatches[index].color);
        paint_numbers(&painter, model, index, cell_rect);
        // The selected step's weight, as a bar along the bottom
        if let Some(weight) = model.get_shown_weight(index).filter(|weight| *weight > 0f32) {
            let height = (cell * 0.14).max(3f32);
            let bar = Rect::from_min_size(
                Pos2::new(cell_rect.left(), cell_rect.bottom() - height),
                Vec2::new(cell_rect.width() * weight, height),
            );
            painter.rect_filled(bar.expand(1f32), 0f32, egui::Color32::BLACK);
            painter.rect_filled(bar, 0f32, egui::Color32::WHITE);
        }
        // In no range's core colors, or in several
        if model.owners[index].len() != 1 && !model.definitions.is_empty() {
            let corners = cell_rect.shrink(cell * 0.2);
            let stroke = Stroke::new(2f32, ERROR_COLOR);
            painter.line_segment([corners.left_top(), corners.right_bottom()], stroke);
            painter.line_segment([corners.right_top(), corners.left_bottom()], stroke);
        }
    }
    // The selected range: its core outlined, its extensions underlined
    if let Some(range) = model.selected {
        for index in 0..len {
            let cell_rect = get_cell(index);
            match model.get_role(range, index) {
                Some(Role::Core) => {
                    painter.rect_stroke(cell_rect.shrink(1f32), 0f32, Stroke::new(2f32, selection), StrokeKind::Inside);
                }
                Some(Role::Darker | Role::Lighter) => {
                    let bottom = cell_rect.bottom() - 3f32;
                    painter.line_segment(
                        [Pos2::new(cell_rect.left() + 3f32, bottom), Pos2::new(cell_rect.right() - 3f32, bottom)],
                        Stroke::new(3f32, selection),
                    );
                }
                None => (),
            }
        }
    }

    if let Some(index) = model.picked_index.filter(|_| model.mode == Mode::Colors) {
        let cell_rect = get_cell(index);
        painter.rect_stroke(cell_rect, 0f32, Stroke::new(3f32, egui::Color32::BLACK), StrokeKind::Inside);
        painter.rect_stroke(cell_rect.shrink(1f32), 0f32, Stroke::new(1.5, egui::Color32::WHITE), StrokeKind::Inside);
    }

    let mut interaction = Interaction::default();
    let get_index = |position: Pos2| {
        let offset = (position - rect.min) / cell;
        let index = offset.y.floor() as usize * COLUMNS + offset.x.floor() as usize;
        (rect.contains(position) && index < len).then_some(index)
    };
    let hovered = response.hover_pos().and_then(get_index);
    if let Some(index) = hovered {
        painter.rect_stroke(get_cell(index), 0f32, Stroke::new(1f32, egui::Color32::WHITE), StrokeKind::Inside);
        interaction.hovered = Some(index);
    }
    match model.tool {
        Tool::Select => {
            if let Some(index) = hovered
                && response.clicked()
            {
                interaction.clicked = Some(index);
            }
            if let Some(index) = hovered
                && response.clicked()
                && let Some(range) = model.owners[index].first()
            {
                interaction.picked = Some(match ui.input(|input| input.modifiers.command) {
                    true => Pick::Compare(*range),
                    false => Pick::Select(*range),
                });
            }
        }
        _ => paint(ui, &response, get_index, cell, &mut interaction),
    }
    interaction
}

/// Indices under the pointer while a button is held, including those it
/// passed over since the last frame
fn paint(
    ui: &egui::Ui,
    response: &egui::Response,
    get_index: impl Fn(Pos2) -> Option<usize>,
    cell: f32,
    interaction: &mut Interaction,
) {
    let last_id = response.id.with("last pointer");
    let pointer = ui.input(|input| input.pointer.interact_pos());
    let (Some(pointer), true) = (pointer, response.is_pointer_button_down_on()) else {
        ui.data_mut(|data| data.remove::<Pos2>(last_id));
        return;
    };
    let last = ui.data(|data| data.get_temp::<Pos2>(last_id)).unwrap_or(pointer);
    ui.data_mut(|data| data.insert_temp(last_id, pointer));
    let samples = ((pointer - last).length() / (cell * 0.25)).ceil().max(1f32) as usize;
    for sample in 0..=samples {
        let position = last.lerp(pointer, sample as f32 / samples as f32);
        if let Some(index) = get_index(position)
            && !interaction.painted.contains(&index)
        {
            interaction.painted.push(index);
        }
    }
    interaction.stroke = true;
    interaction.erase = ui.input(|input| input.pointer.secondary_down());
}
