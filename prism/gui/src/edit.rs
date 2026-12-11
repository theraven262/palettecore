//! The transforms of the source palette and the range pairs, as edited

use palettecore::color_palette::SourceTransform;
use eframe::egui::{self, SliderClamping};

use crate::graph::{ERROR_COLOR, WARNING_COLOR};
use crate::model::Model;

pub fn show_transforms(ui: &mut egui::Ui, model: &mut Model) {
    ui.horizontal(|ui| {
        ui.strong("Transforms");
        ui.menu_button("Add", |ui| {
            if ui.button("Multiply").on_hover_text("lightness times a factor").clicked() {
                model.edit.transforms.push(SourceTransform::Multiply { factor: 1f32 });
            }
            if ui
                .button("Contrast")
                .on_hover_text("lightness spread away from each range's middle, or a fixed lightness")
                .clicked()
            {
                model.edit.transforms.push(SourceTransform::Contrast { amount: 0f32, pivot: None });
            }
        });
    });
    ui.weak("applied to the source lightness in order, before mapping");
    let count = model.edit.transforms.len();
    let mut moved = None;
    let mut removed = None;
    for (position, transform) in model.edit.transforms.iter_mut().enumerate() {
        ui.push_id(position, |ui| {
            ui.horizontal(|ui| {
                ui.label(format!("{}.", position + 1));
                match transform {
                    SourceTransform::Multiply { factor } => {
                        ui.label("Multiply");
                        ui.add(egui::Slider::new(factor, 0.5f32..=2f32).clamping(SliderClamping::Never).max_decimals(4));
                    }
                    SourceTransform::Contrast { amount, .. } => {
                        ui.label("Contrast");
                        ui.add(egui::Slider::new(amount, -1f32..=1f32).clamping(SliderClamping::Never).max_decimals(4));
                    }
                }
                if ui.add_enabled(position > 0, egui::Button::new("⏶")).on_hover_text("apply earlier").clicked() {
                    moved = Some((position, position - 1));
                }
                if ui.add_enabled(position + 1 < count, egui::Button::new("⏷")).on_hover_text("apply later").clicked() {
                    moved = Some((position, position + 1));
                }
                if ui.button("✕").on_hover_text("remove").clicked() {
                    removed = Some(position);
                }
            });
            if let SourceTransform::Contrast { pivot, .. } = transform {
                ui.horizontal(|ui| {
                    ui.add_space(18f32);
                    ui.label("around");
                    if ui.selectable_label(pivot.is_none(), "each range's middle").clicked() {
                        *pivot = None;
                    }
                    if ui.selectable_label(pivot.is_some(), "lightness").clicked() && pivot.is_none() {
                        *pivot = Some(50f32);
                    }
                    if let Some(value) = pivot {
                        ui.add(egui::DragValue::new(value).range(0f32..=100f32).speed(0.2));
                    }
                });
            }
        });
    }
    if let Some((from, to)) = moved {
        model.edit.transforms.swap(from, to);
    }
    if let Some(position) = removed {
        model.edit.transforms.remove(position);
    }
    if count == 0 {
        ui.weak("none: source colors are mapped at their own lightness");
    }
}

/// Every source range with its target, whether the graph shows it and
/// how many target colors its colors become
pub fn show_pairs(ui: &mut egui::Ui, model: &mut Model) {
    let (Some(source), Some(target)) = (&model.source, &model.target) else {
        ui.weak("Open both palettes to edit the mapping.");
        return;
    };
    let mut changes: Vec<(String, Option<String>)> = vec![];
    let mut spread_changes: Vec<(String, Option<f32>)> = vec![];
    let mut toggled: Vec<String> = vec![];
    let mut hide_all = false;
    ui.horizontal(|ui| {
        ui.strong("Ranges");
        if ui.button("Show all").clicked() {
            model.hidden.clear();
        }
        if ui.button("Hide all").clicked() {
            hide_all = true;
        }
        if ui
            .button("Map same names")
            .on_hover_text("map unmapped source ranges to the target range of the same name")
            .clicked()
        {
            for range in &source.ranges {
                if model.edit.get_target(&range.name).is_none() && target.find_range(&range.name).is_some() {
                    changes.push((range.name.clone(), Some(range.name.clone())));
                }
            }
        }
    });
    egui::Grid::new("pairs").num_columns(5).striped(true).show(ui, |ui| {
        for range in &source.ranges {
            let mut shown = !model.hidden.contains(&range.name);
            if ui.checkbox(&mut shown, "").on_hover_text("show in the graph").changed() {
                toggled.push(range.name.clone());
            }
            ui.label(&range.name);
            let current = model.edit.get_target(&range.name).map(str::to_string);
            let missing = current.as_deref().is_some_and(|name| target.find_range(name).is_none());
            let text = match &current {
                Some(name) if missing => egui::RichText::new(format!("{name}?")).color(WARNING_COLOR),
                Some(name) => egui::RichText::new(name),
                None => egui::RichText::new("not mapped").color(WARNING_COLOR),
            };
            let mut chosen = current.clone();
            egui::ComboBox::from_id_salt(("target", &range.name))
                .selected_text(text)
                .height(500f32)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut chosen, None, "not mapped");
                    for target_range in &target.ranges {
                        ui.selectable_value(&mut chosen, Some(target_range.name.clone()), &target_range.name);
                    }
                });
            if chosen != current {
                changes.push((range.name.clone(), chosen));
            }
            let reach = model.edit.get_spread(&range.name);
            ui.horizontal(|ui| {
                let mut spread = reach.is_some();
                if ui
                    .checkbox(&mut spread, "spread")
                    .on_hover_text("keep the range's colors on target colors of their own where that costs little lightness")
                    .changed()
                {
                    spread_changes.push((range.name.clone(), spread.then_some(DEFAULT_REACH)));
                }
                if let Some(mut value) = reach {
                    let response = ui
                        .add(egui::DragValue::new(&mut value).range(0f32..=100f32).speed(0.1).max_decimals(1))
                        .on_hover_text("reach: the most lightness error, in total, taken on to keep two colors apart");
                    if response.changed() {
                        spread_changes.push((range.name.clone(), Some(value)));
                    }
                }
            });
            match model.get_counts(range).filter(|_| current.is_some() && !missing) {
                Some((colors, distinct)) if distinct < colors => {
                    ui.label(format!("{colors}→{distinct}"))
                        .on_hover_text(format!("{} source colors share target colors", colors - distinct));
                }
                Some((colors, distinct)) => {
                    ui.weak(format!("{colors}→{distinct}"));
                }
                None => {
                    ui.label("");
                }
            }
            ui.end_row();
        }
    });
    let stale: Vec<String> = model
        .edit
        .pairs
        .iter()
        .map(|(from, _)| from.clone())
        .filter(|from| source.find_range(from).is_none())
        .collect();
    if !stale.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(WARNING_COLOR, format!("pairs of source ranges not in the palette: {}", stale.join(", ")));
            if ui.button("Remove them").clicked() {
                changes.extend(stale.into_iter().map(|name| (name, None)));
            }
        });
    }
    for (from, to) in changes {
        model.edit.set_target(&from, to);
    }
    for (name, reach) in spread_changes {
        model.edit.set_spread(&name, reach);
    }
    if hide_all {
        model.hidden = source.ranges.iter().map(|range| range.name.clone()).collect();
    }
    for name in toggled {
        if !model.hidden.remove(&name) {
            model.hidden.insert(name);
        }
    }
    show_overrides(ui, model);
}

/// Reach of a range when spreading is turned on
const DEFAULT_REACH: f32 = 6f32;

/// How many colors are overridden, which of those are no longer needed,
/// and colors out of order
fn show_overrides(ui: &mut egui::Ui, model: &mut Model) {
    let count = model.edit.overrides.len();
    let redundant = model.get_redundant_overrides();
    let out_of_order = model
        .mapped
        .as_ref()
        .map_or(0, |mapped| mapped.out_of_order.iter().filter(|out| **out).count());
    ui.add_space(6f32);
    ui.horizontal_wrapped(|ui| {
        ui.label(format!("{count} overridden colors"));
        if ui.add_enabled(count > 0, egui::Button::new("Clear all")).clicked() {
            model.edit.overrides.clear();
        }
        if !redundant.is_empty() {
            ui.colored_label(WARNING_COLOR, format!("{} give what the color maps to anyway", redundant.len()));
            if ui.button("Clear those").clicked() {
                for index in redundant {
                    model.edit.set_override(index, None);
                }
            }
        }
    });
    if out_of_order > 0 {
        ui.colored_label(
            ERROR_COLOR,
            format!("{out_of_order} colors map out of lightness order within their range"),
        );
    }
    ui.weak("in the graph: click or drag from a source color to a target color to override it; right-click removes the override");
}
