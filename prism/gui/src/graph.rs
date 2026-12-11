//! Source colors and the target colors they map to, by lightness: one group
//! per target range, with a row for each source range mapped into it

use std::collections::BTreeMap;

use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, Vec2};

use crate::model::{Focus, Model, RangeInfo, Side};

pub const WARNING_COLOR: Color32 = Color32::from_rgb(230, 160, 60);
pub const ERROR_COLOR: Color32 = Color32::from_rgb(230, 90, 90);
/// Lines of overridden colors
pub const OVERRIDE_COLOR: Color32 = Color32::from_rgb(110, 170, 255);
const NAME_WIDTH: f32 = 170f32;
const ROW: f32 = 24f32;
/// Height of the lines between the source rows and the target row
const LINKS: f32 = 44f32;
const HEADER: f32 = 22f32;
const SPACING: f32 = 16f32;
const RADIUS: f32 = 6f32;
const RIGHT_PAD: f32 = 16f32;
/// How near the pointer must be to a point to hover it
const REACH: f32 = 9f32;

/// Target range and the source ranges shown mapped into it; no target for
/// the source ranges that are not mapped
struct Group<'a> {
    target: Option<&'a RangeInfo>,
    sources: Vec<&'a RangeInfo>,
}

impl Group<'_> {
    fn get_height(&self) -> f32 {
        let rows = self.sources.len() as f32 * ROW;
        match self.target {
            Some(_) => HEADER + rows + LINKS + ROW + SPACING,
            None => HEADER + rows + SPACING,
        }
    }
}

fn create_groups<'a>(model: &Model, source: &'a Side, target: &'a Side) -> Vec<Group<'a>> {
    let shown: Vec<&RangeInfo> = source.ranges.iter().filter(|range| !model.hidden.contains(&range.name)).collect();
    let mut groups: Vec<Group> = target
        .ranges
        .iter()
        .map(|target_range| Group {
            target: Some(target_range),
            sources: shown
                .iter()
                .copied()
                .filter(|range| model.edit.get_target(&range.name) == Some(target_range.name.as_str()))
                .collect(),
        })
        .filter(|group| !group.sources.is_empty())
        .collect();
    let unmapped: Vec<&RangeInfo> = shown
        .iter()
        .copied()
        .filter(|range| model.edit.get_target(&range.name).and_then(|name| target.find_range(name)).is_none())
        .collect();
    if !unmapped.is_empty() {
        groups.push(Group {
            target: None,
            sources: unmapped,
        });
    }
    groups
}

/// What the pointer did in the graph
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum GraphAction {
    /// A source color was picked to override, or the pick dropped
    Arm(Option<usize>),
    /// The source color is to map to the target color, or as its
    /// lightness gives
    Override(usize, Option<usize>),
}

#[derive(Default)]
pub struct GraphResponse {
    pub hovered: Option<Focus>,
    pub action: Option<GraphAction>,
}

/// Draws the graph in the rest of `ui`; `armed` is the source color
/// picked to override
pub fn show_graph(ui: &mut egui::Ui, model: &Model, focus: Option<Focus>, armed: Option<usize>) -> GraphResponse {
    let mut result = GraphResponse::default();
    let (Some(source), Some(target), Some(mapped)) = (&model.source, &model.target, &model.mapped) else {
        ui.weak("Open a source and a target palette, each with its ranges.");
        return result;
    };
    let groups = create_groups(model, source, target);
    if groups.is_empty() {
        ui.weak("Every source range is hidden.");
        return result;
    }
    // Wide enough for every lightness shown, in tens
    let highest = source
        .swatches
        .iter()
        .chain(&mapped.transformed)
        .chain(&target.swatches)
        .map(|swatch| swatch.lightness)
        .fold(100f32, f32::max);
    let top_level = (highest / 10f32).ceil() * 10f32;
    let focused_sources = model.get_focused_sources(focus);
    let focused_targets = model.get_focused_targets(focus);
    let visuals = ui.visuals().clone();
    let weak = visuals.weak_text_color();
    let strong = visuals.strong_text_color();
    let grid_color = visuals.widgets.noninteractive.bg_stroke.color;

    // The lightness scale, above the scrolled groups
    let (axis, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 18f32), Sense::hover());
    let plot_left = axis.left() + NAME_WIDTH;
    let plot_width = (axis.width() - NAME_WIDTH - RIGHT_PAD).max(50f32);
    let get_x = move |lightness: f32| plot_left + lightness.clamp(0f32, top_level) / top_level * plot_width;
    let axis_painter = ui.painter_at(axis);
    axis_painter.text(axis.left_center() + Vec2::new(4f32, 0f32), Align2::LEFT_CENTER, "lightness", FontId::proportional(11f32), weak);
    for level in (0..=top_level as usize).step_by(10) {
        axis_painter.text(
            Pos2::new(get_x(level as f32), axis.center().y),
            Align2::CENTER_CENTER,
            level.to_string(),
            FontId::proportional(10f32),
            weak,
        );
    }

    let mut hovered: Option<(f32, Focus)> = None;
    egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        let height: f32 = groups.iter().map(Group::get_height).sum();
        let (area, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::click_and_drag());
        let painter = ui.painter_at(area);
        let pointer = response.hover_pos().or_else(|| response.interact_pointer_pos());
        let mut armed_point = None;
        let mut consider = |position: Pos2, candidate: Focus| {
            if let Some(pointer) = pointer {
                let distance = position.distance(pointer);
                if distance < REACH && hovered.is_none_or(|(best, _)| distance < best) {
                    hovered = Some((distance, candidate));
                }
            }
        };
        let mut top = area.top();
        for group in &groups {
            let group_rect = Rect::from_min_size(Pos2::new(area.left(), top), Vec2::new(area.width(), group.get_height()));
            if !painter.clip_rect().intersects(group_rect) {
                top += group.get_height();
                continue;
            }
            let content_top = top + HEADER;
            let target_y = content_top + group.sources.len() as f32 * ROW + LINKS + ROW / 2f32;
            let bottom = match group.target {
                Some(_) => target_y + ROW / 2f32,
                None => content_top + group.sources.len() as f32 * ROW,
            };
            for level in (0..=top_level as usize).step_by(10) {
                let x = get_x(level as f32);
                painter.line_segment([Pos2::new(x, content_top), Pos2::new(x, bottom)], Stroke::new(1f32, grid_color));
            }

            // Source colors per target color, within the group
            let mut incoming: BTreeMap<usize, usize> = BTreeMap::new();
            for range in &group.sources {
                for index in &range.core {
                    if let Some(mapped_index) = mapped.targets[*index] {
                        *incoming.entry(mapped_index).or_default() += 1;
                    }
                }
            }

            // Header: the target range and what of it is used
            let header = match group.target {
                Some(target_range) => {
                    let used = target_range.members.iter().filter(|index| incoming.contains_key(index)).count();
                    format!("uses {used} of {} colors", target_range.members.len())
                }
                None => "not mapped".to_string(),
            };
            let header_y = top + HEADER / 2f32;
            let name = group.target.map_or("—", |range| range.name.as_str());
            let name_rect = painter.text(Pos2::new(area.left() + 4f32, header_y), Align2::LEFT_CENTER, name, FontId::proportional(14f32), strong);
            painter.text(
                Pos2::new(name_rect.right() + 10f32, header_y),
                Align2::LEFT_CENTER,
                header,
                FontId::proportional(11f32),
                weak,
            );

            let target_points: BTreeMap<usize, Pos2> = group
                .target
                .map(|range| {
                    range
                        .members
                        .iter()
                        .map(|index| (*index, Pos2::new(get_x(target.swatches[*index].lightness), target_y)))
                        .collect()
                })
                .unwrap_or_default();

            // Lines under every point
            for (row, range) in group.sources.iter().enumerate() {
                let y = content_top + row as f32 * ROW + ROW / 2f32;
                for index in &range.core {
                    let Some(end) = mapped.targets[*index].and_then(|mapped_index| target_points.get(&mapped_index)) else {
                        continue;
                    };
                    let start = Pos2::new(get_x(mapped.transformed[*index].lightness), y + RADIUS);
                    let stroke = if focused_sources.contains(index) {
                        Stroke::new(2f32, strong)
                    } else if mapped.out_of_order[*index] {
                        Stroke::new(1.5, ERROR_COLOR)
                    } else if model.edit.get_override(*index).is_some() {
                        Stroke::new(1.5, OVERRIDE_COLOR)
                    } else {
                        Stroke::new(1f32, weak.gamma_multiply(0.45))
                    };
                    painter.line_segment([start, *end - Vec2::new(0f32, RADIUS)], stroke);
                }
            }

            // Source rows
            for (row, range) in group.sources.iter().enumerate() {
                let y = content_top + row as f32 * ROW + ROW / 2f32;
                let mut label = range.name.clone();
                if let Some((colors, distinct)) = model.get_counts(range).filter(|_| group.target.is_some()) {
                    label += &format!("  {colors}→{distinct}");
                }
                painter.text(Pos2::new(area.left() + 12f32, y), Align2::LEFT_CENTER, label, FontId::proportional(12f32), visuals.text_color());
                // Colors of the row that share a target color
                let mut shared: BTreeMap<usize, usize> = BTreeMap::new();
                for index in &range.core {
                    if let Some(mapped_index) = mapped.targets[*index] {
                        *shared.entry(mapped_index).or_default() += 1;
                    }
                }
                for index in &range.core {
                    let point = Pos2::new(get_x(mapped.transformed[*index].lightness), y);
                    let before = source.swatches[*index].lightness;
                    if model.show_before && (before - mapped.transformed[*index].lightness).abs() >= 0.05 {
                        let x = get_x(before);
                        let faint = Stroke::new(1f32, weak.gamma_multiply(0.6));
                        painter.line_segment([Pos2::new(x, y - 4f32), Pos2::new(x, y + 4f32)], faint);
                        painter.line_segment([Pos2::new(x, y), point], faint);
                    }
                }
                for index in &range.core {
                    let point = Pos2::new(get_x(mapped.transformed[*index].lightness), y);
                    let merged = mapped.targets[*index].is_some_and(|mapped_index| shared[&mapped_index] > 1);
                    let outline = if mapped.out_of_order[*index] {
                        Stroke::new(2f32, ERROR_COLOR)
                    } else if merged {
                        Stroke::new(2f32, WARNING_COLOR)
                    } else {
                        Stroke::new(1f32, Color32::from_black_alpha(160))
                    };
                    painter.circle(point, RADIUS, source.swatches[*index].color, outline);
                    if armed == Some(*index) {
                        painter.circle_stroke(point, RADIUS + 3f32, Stroke::new(2f32, OVERRIDE_COLOR));
                        armed_point = Some(point);
                    }
                    if focused_sources.contains(index) {
                        painter.circle_stroke(point, RADIUS + 2.5, Stroke::new(1.5, strong));
                    }
                    consider(point, Focus::Source(*index));
                }
            }

            // Target row: core colors as circles, extensions as squares,
            // colors no source color maps to faded
            if let Some(target_range) = group.target {
                painter.text(
                    Pos2::new(area.left() + 4f32, target_y),
                    Align2::LEFT_CENTER,
                    format!("→ {}", target_range.name),
                    FontId::proportional(12f32),
                    strong,
                );
                for index in &target_range.members {
                    let point = target_points[index];
                    let count = incoming.get(index).copied().unwrap_or(0);
                    let mut color = target.swatches[*index].color;
                    if count == 0 {
                        color = color.gamma_multiply(0.35);
                    }
                    let outline = match count {
                        0 => Stroke::new(1f32, weak.gamma_multiply(0.5)),
                        1 => Stroke::new(1f32, Color32::from_black_alpha(160)),
                        _ => Stroke::new(2f32, WARNING_COLOR),
                    };
                    match target_range.is_core(*index) {
                        true => {
                            painter.circle(point, RADIUS, color, outline);
                        }
                        false => {
                            let square = Rect::from_center_size(point, Vec2::splat(RADIUS * 1.8));
                            painter.rect(square, 0f32, color, outline, StrokeKind::Middle);
                        }
                    }
                    if count > 1 {
                        painter.text(
                            point + Vec2::new(0f32, RADIUS + 1f32),
                            Align2::CENTER_TOP,
                            count.to_string(),
                            FontId::proportional(10f32),
                            WARNING_COLOR,
                        );
                    }
                    if focused_targets.contains(index) {
                        painter.circle_stroke(point, RADIUS + 2.5, Stroke::new(1.5, strong));
                    }
                    consider(point, Focus::Target(*index));
                }
            }
            top += group.get_height();
        }
        // The override being made, from the picked color to the pointer
        if let (Some(start), Some(end)) = (armed_point, pointer) {
            painter.add(egui::Shape::dashed_line(&[start, end], Stroke::new(1.5, OVERRIDE_COLOR), 5f32, 4f32));
        }
        let pointed = hovered.map(|(_, focus)| focus);
        result.action = get_action(&response, pointed, armed);
    });
    result.hovered = hovered.map(|(_, focus)| focus);
    result
}

/// Click or drag from a source color to a target color overrides it; a
/// right click removes the override
fn get_action(response: &egui::Response, pointed: Option<Focus>, armed: Option<usize>) -> Option<GraphAction> {
    if response.secondary_clicked() {
        return match pointed {
            Some(Focus::Source(index)) => Some(GraphAction::Override(index, None)),
            _ => Some(GraphAction::Arm(None)),
        };
    }
    if response.drag_started()
        && let Some(Focus::Source(index)) = pointed
    {
        return Some(GraphAction::Arm(Some(index)));
    }
    if response.drag_stopped() || response.clicked() {
        return match (pointed, armed) {
            (Some(Focus::Target(target)), Some(source)) => Some(GraphAction::Override(source, Some(target))),
            (Some(Focus::Source(index)), Some(source)) if index == source && response.clicked() => Some(GraphAction::Arm(None)),
            (Some(Focus::Source(index)), _) if response.clicked() => Some(GraphAction::Arm(Some(index))),
            // A drag let go over a source color keeps the pick
            (Some(Focus::Source(_)), _) => None,
            _ => Some(GraphAction::Arm(None)),
        };
    }
    None
}
