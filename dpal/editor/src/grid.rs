//! The palette as a grid of 16 columns, marking the selected range and
//! indices with problems

use eframe::egui::{self, Align2, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

use crate::app::{COLUMNS, ERROR_COLOR, Interaction, Model, Pick, Role};

pub fn show_grid(ui: &mut egui::Ui, model: &Model) -> Interaction {
    let len = model.swatches.len();
    let rows = len.div_ceil(COLUMNS);
    let cell = (ui.available_width() / COLUMNS as f32).floor().clamp(16f32, 48f32);
    let (rect, response) = ui.allocate_exact_size(Vec2::new(COLUMNS as f32, rows as f32) * cell, Sense::click());
    let painter = ui.painter_at(rect);
    let get_cell = |index: usize| {
        let (column, row) = ((index % COLUMNS) as f32, (index / COLUMNS) as f32);
        Rect::from_min_size(rect.min + Vec2::new(column, row) * cell, Vec2::splat(cell))
    };
    let selection = ui.visuals().selection.stroke.color;

    for index in 0..len {
        let cell_rect = get_cell(index);
        painter.rect_filled(cell_rect, 0f32, model.swatches[index].color);
        let text_color = model.get_text_color(index);
        if model.show_lightness {
            painter.text(
                cell_rect.center() + Vec2::new(0f32, cell * 0.12),
                Align2::CENTER_CENTER,
                format!("{:.0}", model.swatches[index].lightness),
                FontId::proportional((cell * 0.34).max(8f32)),
                text_color,
            );
        }
        if model.show_indices {
            painter.text(
                cell_rect.left_top() + Vec2::splat(2f32),
                Align2::LEFT_TOP,
                index.to_string(),
                FontId::proportional((cell * 0.24).max(7f32)),
                text_color,
            );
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

    let mut interaction = Interaction::default();
    let hovered = response.hover_pos().and_then(|position| {
        let offset = (position - rect.min) / cell;
        let index = offset.y.floor() as usize * COLUMNS + offset.x.floor() as usize;
        (index < len).then_some(index)
    });
    if let Some(index) = hovered {
        painter.rect_stroke(get_cell(index), 0f32, Stroke::new(1f32, egui::Color32::WHITE), StrokeKind::Inside);
        interaction.hovered = Some(index);
        if response.clicked()
            && let Some(range) = model.owners[index].first()
        {
            interaction.picked = Some(match ui.input(|input| input.modifiers.command) {
                true => Pick::Compare(*range),
                false => Pick::Select(*range),
            });
        }
    }
    interaction
}
