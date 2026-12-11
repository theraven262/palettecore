//! Lightness of each color of the selected range, darkest first, with the
//! steps between neighbours; ranges to compare are drawn alongside

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, Vec2};

use crate::model::{Interaction, Mode, Model, Role, View};

/// Steps smaller than this are hard to tell apart
const SMALL_STEP: f32 = 2f32;
const WARNING_COLOR: Color32 = Color32::from_rgb(230, 160, 60);
const POINT_RADIUS: f32 = 5f32;

pub fn show_chart(ui: &mut egui::Ui, model: &Model) -> Interaction {
    let mut interaction = Interaction::default();
    let Some(selected) = model.selected else {
        ui.weak("select a range to chart it");
        return interaction;
    };
    let shown: Vec<usize> = std::iter::once(selected)
        .chain(model.compared.iter().copied().filter(|range| *range != selected))
        .collect();
    let members: Vec<Vec<usize>> = shown.iter().map(|range| model.get_members_by_lightness(*range)).collect();
    let steps: Vec<f32> = members[0]
        .windows(2)
        .map(|pair| model.swatches[pair[1]].lightness - model.swatches[pair[0]].lightness)
        .collect();

    // Summary of the selected range
    ui.horizontal_wrapped(|ui| {
        ui.strong(&model.definitions[selected].name);
        let lightness = |index: &usize| model.swatches[*index].lightness;
        if let (Some(first), Some(last)) = (members[0].first(), members[0].last()) {
            ui.label(format!("{} colors, lightness {:.1}–{:.1}", members[0].len(), lightness(first), lightness(last)));
        }
        if !steps.is_empty() {
            let smallest = steps.iter().copied().fold(f32::INFINITY, f32::min);
            let largest = steps.iter().copied().fold(0f32, f32::max);
            let mean = steps.iter().sum::<f32>() / steps.len() as f32;
            ui.label(format!("steps {smallest:.1} smallest · {mean:.1} mean · {largest:.1} largest"));
            let small = steps.iter().filter(|step| **step < SMALL_STEP).count();
            if small > 0 {
                ui.colored_label(WARNING_COLOR, format!("{small} below {SMALL_STEP}"));
            }
        }
        for range in &shown[1..] {
            ui.weak(format!("· {}", model.definitions[*range].name));
        }
    });

    let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    let painter = ui.painter_at(rect);
    let plot = Rect::from_min_max(rect.min + Vec2::new(34f32, 8f32), rect.max - Vec2::new(10f32, 22f32));
    let weak = ui.visuals().weak_text_color();
    let grid = ui.visuals().widgets.noninteractive.bg_stroke.color;
    let get_y = |lightness: f32| plot.bottom() - lightness.clamp(0f32, 100f32) / 100f32 * plot.height();
    for level in (0..=100).step_by(10) {
        let y = get_y(level as f32);
        painter.line_segment([Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)], Stroke::new(1f32, grid));
        painter.text(Pos2::new(plot.left() - 6f32, y), Align2::RIGHT_CENTER, level.to_string(), FontId::proportional(10f32), weak);
    }
    let longest = members.iter().map(Vec::len).max().unwrap_or(1).max(1);
    let column = plot.width() / longest as f32;
    let get_point = |position: usize, index: usize| {
        Pos2::new(plot.left() + (position as f32 + 0.5) * column, get_y(model.swatches[index].lightness))
    };

    // The selected range's source lightness, faint under its edited colors
    let edited = model.mode == Mode::Colors && model.view != View::Source;
    if edited && members[0].iter().any(|index| (model.source_lightness[*index] - model.swatches[*index].lightness).abs() >= 0.05) {
        let faint = weak.gamma_multiply(0.6);
        let points: Vec<Pos2> = members[0]
            .iter()
            .enumerate()
            .map(|(position, index)| Pos2::new(get_point(position, *index).x, get_y(model.source_lightness[*index])))
            .collect();
        painter.add(Shape::dashed_line(&points, Stroke::new(1f32, faint), 4f32, 3f32));
        for point in &points {
            painter.circle_stroke(*point, POINT_RADIUS * 0.6, Stroke::new(1f32, faint));
        }
        painter.text(
            Pos2::new(plot.right(), plot.top()),
            Align2::RIGHT_TOP,
            "dashed: source lightness",
            FontId::proportional(10f32),
            weak,
        );
    }

    let pointer = response.hover_pos();
    let mut nearest: Option<(f32, usize)> = None;
    // Compared ranges under the selected one
    for (order, (range, members)) in shown.iter().zip(&members).enumerate().rev() {
        let points: Vec<Pos2> = members.iter().enumerate().map(|(position, index)| get_point(position, *index)).collect();
        let middle = members[members.len() / 2];
        let line_color = match order {
            0 => ui.visuals().strong_text_color(),
            _ => model.swatches[middle].color,
        };
        let width = if order == 0 { 2f32 } else { 1.5 };
        painter.add(Shape::line(points.clone(), Stroke::new(width, line_color)));
        for (point, index) in points.iter().zip(members) {
            let color = model.get_shown_color(*range, *index, ui.visuals().panel_fill);
            let outline = Stroke::new(1f32, line_color);
            // Core colors are circles, extensions squares
            match model.get_role(*range, *index) {
                Some(Role::Core) => {
                    painter.circle(*point, POINT_RADIUS, color, outline);
                }
                _ => {
                    let square = Rect::from_center_size(*point, Vec2::splat(POINT_RADIUS * 1.8));
                    painter.rect(square, 0f32, color, outline, egui::StrokeKind::Middle);
                }
            }
            if let Some(pointer) = pointer {
                let distance = point.distance(pointer);
                if distance < 12f32 && nearest.is_none_or(|(best, _)| distance < best) {
                    nearest = Some((distance, *index));
                }
            }
        }
    }
    // Steps of the selected range, between its points
    for (position, step) in steps.iter().enumerate() {
        let x = plot.left() + (position as f32 + 1f32) * column;
        let color = match *step < SMALL_STEP {
            true => WARNING_COLOR,
            false => weak,
        };
        if column >= 22f32 || *step < SMALL_STEP {
            painter.text(Pos2::new(x, plot.bottom() + 4f32), Align2::CENTER_TOP, format!("{step:.1}"), FontId::proportional(10f32), color);
        }
    }
    if let Some((_, index)) = nearest {
        interaction.hovered = Some(index);
    }
    interaction
}
