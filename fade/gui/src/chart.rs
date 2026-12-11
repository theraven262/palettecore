//! How the colors of one range fade over the rows: each color's darkened
//! lightness as a line, the colors it becomes as marks, and the stops as
//! horizontal lines, the editable ones draggable

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Shape, Stroke, StrokeKind, Vec2};
use pal_fade::colormap::{Cell, FADE_ROWS};

use crate::document::Loaded;

const STOP_COLOR: Color32 = Color32::from_rgb(240, 170, 60);
const FOG_COLOR: Color32 = Color32::from_rgb(120, 170, 230);
const INHERITED_STOP_COLOR: Color32 = Color32::from_gray(140);
const GRID_COLOR: Color32 = Color32::from_gray(55);
const LABEL_COLOR: Color32 = Color32::from_gray(150);
/// Room for the lightness labels on the left and the row labels below
const LEFT: f32 = 34f32;
const BOTTOM: f32 = 18f32;
/// How close the pointer must be to a mark or stop to take it
const REACH: f32 = 6f32;

/// A stop as the chart draws it
pub struct StopLine {
    pub at: f32,
    pub label: String,
    /// Set by the entry edited, so it can be dragged; otherwise it comes
    /// from the defaults and is dashed
    pub editable: bool,
}

/// The fog's first and last rows as the chart draws them
pub struct FogLines {
    pub start: usize,
    pub end: usize,
    /// Set by the entry edited, so they can be dragged; otherwise dashed
    pub editable: bool,
}

/// Which row of the fog
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum FogEdge {
    Start,
    End,
}

#[derive(Default)]
pub struct ChartResponse {
    /// The color (palette index) and row of the mark under the pointer
    pub hovered: Option<(usize, usize)>,
    /// A stop dragged to a new lightness, by its position in the list
    pub moved: Option<(usize, f32)>,
    /// A fog row dragged to another row
    pub moved_fog: Option<(FogEdge, usize)>,
}

/// Draws the chart of `range` (a position in `loaded.names`) in the rest
/// of `ui`; `highlighted` is a palette index drawn above the others, `fog`
/// the range's fog rows, marked when it has fog
pub fn show_chart(
    ui: &mut egui::Ui,
    loaded: &Loaded,
    cells: &[Cell],
    range: usize,
    stops: &[StopLine],
    highlighted: Option<usize>,
    fog: Option<FogLines>,
) -> ChartResponse {
    let mut result = ChartResponse::default();
    let (rect, response) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    let plot = Rect::from_min_max(rect.min + Vec2::new(LEFT, 6f32), rect.max - Vec2::new(8f32, BOTTOM));
    if plot.width() < 40f32 || plot.height() < 40f32 {
        return result;
    }
    let len = loaded.colors.len();
    let mut members: Vec<usize> = (0..len).filter(|index| loaded.range_of[*index] == range).collect();
    members.sort_by(|a, b| loaded.lightness[*a].total_cmp(&loaded.lightness[*b]));
    let highest = members
        .iter()
        .map(|index| loaded.lightness[*index])
        .chain(stops.iter().map(|stop| stop.at))
        .fold(100f32, f32::max);
    let top = (highest * 1.05f32 / 10f32).ceil() * 10f32;
    let get_y = |lightness: f32| plot.bottom() - lightness.clamp(0f32, top) / top * plot.height();
    let get_lightness = |y: f32| ((plot.bottom() - y) / plot.height() * top).clamp(0f32, top);
    let column = plot.width() / FADE_ROWS as f32;
    let get_x = |row: usize| plot.left() + (row as f32 + 0.5f32) * column;
    let painter = ui.painter_at(rect);
    let font = FontId::proportional(11f32);

    // Lightness every 10, rows every 4
    for step in 0..=(top / 10f32) as usize {
        let lightness = step as f32 * 10f32;
        let y = get_y(lightness);
        painter.line_segment([Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)], Stroke::new(1f32, GRID_COLOR));
        painter.text(Pos2::new(plot.left() - 4f32, y), Align2::RIGHT_CENTER, format!("{lightness:.0}"), font.clone(), LABEL_COLOR);
    }
    for row in (0..FADE_ROWS).step_by(4).chain([FADE_ROWS - 1]) {
        painter.text(Pos2::new(get_x(row), plot.bottom() + 3f32), Align2::CENTER_TOP, row.to_string(), font.clone(), LABEL_COLOR);
    }

    if let Some(fog) = &fog {
        for (edge, row, label) in [(FogEdge::Start, fog.start, "fog from"), (FogEdge::End, fog.end, "fog full")] {
            let x = get_x(row);
            let mut hovered = false;
            if fog.editable {
                let band = Rect::from_x_y_ranges((x - REACH)..=(x + REACH), plot.y_range());
                let handle = ui.interact(band, ui.scope_id().with(("fog", label)), Sense::drag());
                hovered = handle.hovered() || handle.dragged();
                if hovered {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                }
                if handle.dragged()
                    && let Some(pointer) = handle.interact_pointer_pos()
                {
                    let row = ((pointer.x - plot.left()) / column - 0.5f32).round().clamp(0f32, (FADE_ROWS - 1) as f32);
                    result.moved_fog = Some((edge, row as usize));
                }
            }
            let ends = [Pos2::new(x, plot.top()), Pos2::new(x, plot.bottom())];
            let stroke = Stroke::new(if hovered { 2.5f32 } else { 1.5f32 }, FOG_COLOR);
            match fog.editable {
                true => {
                    painter.line_segment(ends, stroke);
                }
                false => {
                    painter.extend(Shape::dashed_line(&ends, stroke, 6f32, 4f32));
                }
            }
            painter.text(Pos2::new(x + 3f32, plot.top()), Align2::LEFT_TOP, label, font.clone(), FOG_COLOR);
        }
    }

    let pointer = response.hover_pos();
    // The mark nearest the pointer
    let mut nearest: Option<(f32, usize, usize)> = None;
    let mark = Vec2::new((column * 0.7f32).clamp(3f32, 14f32), 4f32);
    let draw_order = members.iter().filter(|index| Some(**index) != highlighted).chain(highlighted.iter().filter(|index| members.contains(index)));
    for index in draw_order {
        let index = *index;
        let emphasised = Some(index) == highlighted;
        let points: Vec<Pos2> = (0..FADE_ROWS).map(|row| Pos2::new(get_x(row), get_y(cells[row * len + index].lightness))).collect();
        let width = if emphasised { 3f32 } else { 1.5f32 };
        painter.add(Shape::line(points, Stroke::new(width, loaded.colors[index])));
        for row in 0..FADE_ROWS {
            let result = cells[row * len + index].index.get_position();
            let center = Pos2::new(get_x(row), get_y(loaded.lightness[result]));
            let mark_rect = Rect::from_center_size(center, mark);
            painter.rect_filled(mark_rect, 1f32, loaded.colors[result]);
            let outline = if emphasised { Color32::WHITE } else { Color32::from_gray(90) };
            painter.rect_stroke(mark_rect, 1f32, Stroke::new(1f32, outline), StrokeKind::Outside);
            if let Some(pointer) = pointer {
                let distance = pointer.distance(center);
                if distance < REACH.max(mark.x / 2f32) && nearest.is_none_or(|(best, _, _)| distance < best) {
                    nearest = Some((distance, index, row));
                }
            }
        }
    }
    result.hovered = nearest.map(|(_, index, row)| (index, row));

    for (position, stop) in stops.iter().enumerate() {
        let y = get_y(stop.at);
        let (color, id) = match stop.editable {
            true => (STOP_COLOR, ui.scope_id().with(("stop", position))),
            false => (INHERITED_STOP_COLOR, ui.scope_id().with(("inherited stop", position))),
        };
        let band = Rect::from_x_y_ranges(plot.x_range(), (y - REACH)..=(y + REACH));
        let mut hovered = false;
        if stop.editable {
            let handle = ui.interact(band, id, Sense::drag());
            hovered = handle.hovered() || handle.dragged();
            if hovered {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeVertical);
            }
            if handle.dragged()
                && let Some(position_now) = handle.interact_pointer_pos()
            {
                result.moved = Some((position, (get_lightness(position_now.y) * 10f32).round() / 10f32));
            }
        }
        let stroke = Stroke::new(if hovered { 2.5f32 } else { 1.5f32 }, color);
        let ends = [Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)];
        match stop.editable {
            true => {
                painter.line_segment(ends, stroke);
            }
            false => {
                painter.extend(Shape::dashed_line(&ends, stroke, 6f32, 4f32));
            }
        }
        painter.text(
            Pos2::new(plot.right() - 4f32, y - 2f32),
            Align2::RIGHT_BOTTOM,
            format!("below {} → {}", stop.at, stop.label),
            font.clone(),
            color,
        );
    }
    result
}
