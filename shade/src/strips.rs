//! Every range as a strip of its colors ordered by lightness

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

use crate::model::{Interaction, Model, Pick, Role};

const NAME_WIDTH: f32 = 150f32;
/// The same with numbers shown or not, so toggling them moves nothing
const SWATCH: f32 = 32f32;
/// Room after the swatches for the lightness span
const SPAN_WIDTH: f32 = 60f32;

pub fn show_strips(ui: &mut egui::Ui, model: &Model) -> Interaction {
    let mut interaction = Interaction::default();
    ui.weak("click a range to chart it · Ctrl+click to compare ranges in the chart · marks under a color: darker or lighter extension");
    let longest = (0..model.definitions.len())
        .map(|range| model.get_members_by_lightness(range).len())
        .max()
        .unwrap_or(1)
        .max(1);
    // Long ranges scroll sideways rather than spill over the panels beside
    egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
        let swatch = SWATCH;
        // Every row as wide as the longest, so selection spans them alike
        let width = (NAME_WIDTH + longest as f32 * swatch + SPAN_WIDTH).max(ui.available_width());
        let background = ui.visuals().panel_fill;
        let selection = ui.visuals().selection;
        for (range, definition) in model.definitions.iter().enumerate() {
            let members = model.get_members_by_lightness(range);
            let (rect, response) = ui.allocate_exact_size(Vec2::new(width, swatch + 8f32), Sense::click());
            let painter = ui.painter_at(rect);
            let selected = model.selected == Some(range);
            if selected {
                painter.rect_filled(rect, 3f32, selection.bg_fill);
            }
            let name_color = match model.compared.contains(&range) {
                true => selection.stroke.color,
                false => ui.visuals().text_color(),
            };
            painter.text(
                rect.left_center() + Vec2::new(6f32, 0f32),
                Align2::LEFT_CENTER,
                &definition.name,
                FontId::proportional(13f32),
                name_color,
            );
            let top = rect.top() + 3f32;
            let mut hovered_swatch = None;
            for (position, index) in members.iter().enumerate() {
                let cell = Rect::from_min_size(
                    Pos2::new(rect.left() + NAME_WIDTH + position as f32 * swatch, top),
                    Vec2::splat(swatch),
                );
                painter.rect_filled(cell, 0f32, model.get_shown_color(range, *index, background));
                palettecore_widgets::paint_numbers(&painter, cell, *index, &model.swatches[*index], model.get_numbers());
                // Extensions are marked under the strip, so the gradient
                // itself stays undisturbed
                if matches!(model.get_role(range, *index), Some(Role::Darker | Role::Lighter)) {
                    painter.line_segment(
                        [Pos2::new(cell.left() + 1f32, cell.bottom() + 3f32), Pos2::new(cell.right() - 1f32, cell.bottom() + 3f32)],
                        Stroke::new(2f32, ui.visuals().weak_text_color()),
                    );
                }
                if response.hover_pos().is_some_and(|pointer| cell.contains(pointer)) {
                    hovered_swatch = Some((*index, cell));
                }
            }
            if let (Some(first), Some(last)) = (members.first(), members.last()) {
                painter.text(
                    Pos2::new(rect.left() + NAME_WIDTH + members.len() as f32 * swatch + 8f32, rect.center().y),
                    Align2::LEFT_CENTER,
                    format!("{:.0}–{:.0}", model.swatches[*first].lightness, model.swatches[*last].lightness),
                    FontId::proportional(11f32),
                    ui.visuals().weak_text_color(),
                );
            }
            if let Some((index, cell)) = hovered_swatch {
                painter.rect_stroke(cell, 0f32, Stroke::new(1f32, Color32::WHITE), StrokeKind::Inside);
                interaction.hovered = Some(index);
            }
            if response.clicked() {
                interaction.picked = Some(match ui.input(|input| input.modifiers.command) {
                    true => Pick::Compare(range),
                    false => Pick::Select(range),
                });
            }
        }
    });
    interaction
}
