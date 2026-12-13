//! The stack of color steps: adding and ordering steps, their settings and
//! their weights

use std::ops::RangeInclusive;

use palettecore::palette_edit::{Operation, Setting, Step};
use palettecore::color_palette::RangeDefinition;
use eframe::egui;
use palettecore_widgets::{edit_hue, edit_oklch_rgb8};

use crate::app::ERROR_COLOR;
use crate::model::{Model, Tool};

pub fn show_steps(ui: &mut egui::Ui, model: &mut Model) {
    show_list(ui, model);
    let Some(position) = model.selected_step.filter(|step| *step < model.steps.len()) else {
        ui.weak("Add a step to change colors.");
        return;
    };
    ui.separator();
    egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
        show_settings(ui, model, position);
        ui.separator();
        show_weights(ui, model, position);
        if !model.step_problems.is_empty() {
            ui.separator();
            for problem in &model.step_problems {
                ui.colored_label(ERROR_COLOR, problem);
            }
        }
    });
}

fn show_list(ui: &mut egui::Ui, model: &mut Model) {
    ui.horizontal_wrapped(|ui| {
        ui.menu_button("Add step", |ui| {
            for operation in Operation::create_all() {
                if ui.button(operation.get_name()).clicked() {
                    let mut step = Step::new(operation);
                    // Starts on the selected range's core colors, which are
                    // most often what a step is for
                    if let Some(range) = model.selected.and_then(|range| model.definitions.get(range)) {
                        step.weights = range.core.iter().map(|index| (*index, 1f32)).collect();
                    }
                    let position = model.selected_step.map_or(model.steps.len(), |step| step + 1);
                    model.steps.insert(position, step);
                    model.selected_step = Some(position);
                    ui.close();
                }
            }
        });
        let Some(position) = model.selected_step.filter(|step| *step < model.steps.len()) else {
            return;
        };
        if ui.button("Duplicate").clicked() {
            model.steps.insert(position + 1, model.steps[position].clone());
            model.selected_step = Some(position + 1);
        }
        if ui.button("Remove").clicked() {
            model.steps.remove(position);
            model.selected_step = match model.steps.is_empty() {
                true => None,
                false => Some(position.min(model.steps.len() - 1)),
            };
        }
        if ui.add_enabled(position > 0, egui::Button::new("Up")).clicked() {
            model.steps.swap(position, position - 1);
            model.selected_step = Some(position - 1);
        }
        if ui.add_enabled(position + 1 < model.steps.len(), egui::Button::new("Down")).clicked() {
            model.steps.swap(position, position + 1);
            model.selected_step = Some(position + 1);
        }
    });
    for (position, step) in model.steps.iter_mut().enumerate() {
        let ranges = get_weighted_ranges(step, &model.definitions);
        ui.horizontal(|ui| {
            ui.checkbox(&mut step.enabled, "").on_hover_text("apply this step");
            let mut text = format!("{}. {}", position + 1, step.operation.get_name());
            if !ranges.is_empty() {
                text += &format!(" · {ranges}");
            }
            if !step.label.is_empty() {
                text += &format!(" · {}", step.label);
            }
            let weighted = step.weights.values().filter(|weight| **weight > 0f32).count();
            text += &format!("  ({weighted} weighted)");
            if ui.selectable_label(model.selected_step == Some(position), text).clicked() {
                model.selected_step = Some(position);
            }
        });
    }
}

/// The ranges a step works on, by its weights on their core colors: their
/// names in definition order, the first two and a count after that, or
/// "all ranges"
fn get_weighted_ranges(step: &Step, definitions: &[RangeDefinition]) -> String {
    let names: Vec<&str> = definitions
        .iter()
        .filter(|definition| definition.core.iter().any(|index| step.get_weight(*index) > 0f32))
        .map(|definition| definition.name.as_str())
        .collect();
    match names.len() {
        0 => String::new(),
        all if all == definitions.len() && all > 2 => "all ranges".to_string(),
        1 | 2 => names.join(", "),
        more => format!("{}, {} +{}", names[0], names[1], more - 2),
    }
}

fn show_settings(ui: &mut egui::Ui, model: &mut Model, position: usize) {
    let names: Vec<String> = model.definitions.iter().map(|definition| definition.name.clone()).collect();
    let default_range = model
        .selected
        .and_then(|range| names.get(range).cloned())
        .or_else(|| names.first().cloned())
        .unwrap_or_default();
    let picked = model.picked_index;
    let picked_color = picked.and_then(|index| model.swatches.get(index)).map(|swatch| {
        let [red, green, blue, _] = swatch.color.to_array();
        [red, green, blue]
    });
    let step = &mut model.steps[position];
    egui::Grid::new("step settings").num_columns(2).show(ui, |ui| {
        ui.label("Label");
        ui.text_edit_singleline(&mut step.label);
        ui.end_row();
        let ranges = (&names[..], default_range.as_str());
        match &mut step.operation {
            Operation::Lightness { add } => {
                edit_setting(ui, "Add", add, ranges, &create_slider(-50f32..=50f32));
            }
            Operation::Hue { rotate } => {
                edit_setting(ui, "Degrees", rotate, ranges, &create_slider(-180f32..=180f32));
            }
            Operation::SetHue { hue } => {
                edit_setting(ui, "Hue", hue, ranges, &|ui, hue| {
                    edit_hue(ui, hue);
                });
                ui.label("");
                ui.weak("along a range the hue turns the way the numbers go: 350 to 370 crosses red");
                ui.end_row();
            }
            Operation::Chroma { scale } => {
                edit_setting(ui, "Scale", scale, ranges, &create_slider(0f32..=3f32));
            }
            Operation::Tint { color, amount } => {
                ui.label("Color");
                ui.vertical(|ui| edit_oklch_rgb8(ui, egui::Id::unique(("tint color", position)), color));
                ui.end_row();
                edit_setting(ui, "Amount", amount, ranges, &create_slider(0f32..=1f32));
            }
            Operation::Replace { colors } => {
                ui.label("Colors");
                ui.weak("each index set to a color, blended by its weight");
                ui.end_row();
                let mut removed = None;
                for (index, color) in colors.iter_mut() {
                    ui.horizontal(|ui| {
                        ui.label(format!("index {index}"));
                        if ui.small_button("✕").on_hover_text("stop replacing this index").clicked() {
                            removed = Some(*index);
                        }
                    });
                    ui.vertical(|ui| edit_oklch_rgb8(ui, egui::Id::unique(("replace color", position, *index)), color));
                    ui.end_row();
                }
                if let Some(index) = removed {
                    colors.remove(&index);
                }
                ui.label("");
                match (picked, picked_color) {
                    (Some(index), Some(color)) if !colors.contains_key(&index) => {
                        if ui.button(format!("Replace index {index}")).clicked() {
                            colors.insert(index, color);
                            step.weights.insert(index, 1f32);
                        }
                    }
                    _ => {
                        ui.weak("click a color with Select to replace it");
                    }
                }
                ui.end_row();
            }
        }
    });
}

/// A slider over `span` that also takes typed values outside it
fn create_slider(span: RangeInclusive<f32>) -> impl Fn(&mut egui::Ui, &mut f32) {
    move |ui, value| {
        ui.add(egui::Slider::new(value, span.clone()).clamping(egui::SliderClamping::Never));
    }
}

/// A setting as a constant, or as values from start to end along a range,
/// each edited by `edit_value`
fn edit_setting(
    ui: &mut egui::Ui,
    label: &str,
    setting: &mut Setting,
    (names, default_range): (&[String], &str),
    edit_value: &dyn Fn(&mut egui::Ui, &mut f32),
) {
    ui.label(label);
    ui.horizontal(|ui| {
        let along = matches!(setting, Setting::Along { .. });
        if ui.selectable_label(!along, "Constant").clicked()
            && let Setting::Along { start, .. } = setting
        {
            *setting = Setting::Constant(*start);
        }
        if ui
            .selectable_label(along, "Along range")
            .on_hover_text("vary from the darkest member of a range to its lightest")
            .clicked()
            && !along
            && let Setting::Constant(value) = setting
        {
            *setting = Setting::Along { range: default_range.to_string(), start: *value, end: *value };
        }
    });
    ui.end_row();
    match setting {
        Setting::Constant(value) => {
            ui.label("");
            edit_value(ui, value);
            ui.end_row();
        }
        Setting::Along { range, start, end } => {
            ui.label("");
            egui::ComboBox::from_id_salt(("along", label))
                .selected_text(range.as_str())
                .show_ui(ui, |ui| {
                    for name in names {
                        ui.selectable_value(range, name.clone(), name);
                    }
                });
            ui.end_row();
            ui.label("  darkest");
            edit_value(ui, start);
            ui.end_row();
            ui.label("  lightest");
            edit_value(ui, end);
            ui.end_row();
        }
    }
}

fn show_weights(ui: &mut egui::Ui, model: &mut Model, position: usize) {
    ui.strong("Weights");
    ui.horizontal(|ui| {
        ui.label("Brush");
        ui.add(egui::Slider::new(&mut model.brush, 0f32..=1f32));
        if ui.selectable_label(model.tool == Tool::Weight, "Paint (W)").clicked() {
            model.tool = Tool::Weight;
        }
    });
    let members = model
        .selected
        .and_then(|range| Some((model.definitions.get(range)?.name.clone(), model.get_core_by_lightness(range))));
    let brush = model.brush;
    let len = model.swatches.len();
    let step = &mut model.steps[position];
    ui.horizontal_wrapped(|ui| {
        if let Some((name, members)) = &members {
            if ui
                .button(format!("Fill {name}"))
                .on_hover_text("give the selected range's core colors the brush weight")
                .clicked()
            {
                for index in members {
                    step.weights.insert(*index, brush);
                }
            }
            if ui
                .button(format!("Ramp {name}"))
                .on_hover_text("weights from 0 at the range's darkest core color to the brush weight at its lightest")
                .clicked()
            {
                let steps = (members.len().max(2) - 1) as f32;
                for (rank, index) in members.iter().enumerate() {
                    step.weights.insert(*index, brush * rank as f32 / steps);
                }
            }
        }
        if ui.button("Fill all").clicked() {
            step.weights = (0..len).map(|index| (index, brush)).collect();
        }
        if ui.button("Invert").on_hover_text("each weight w becomes 1 − w").clicked() {
            step.weights = (0..len).map(|index| (index, 1f32 - step.get_weight(index))).collect();
        }
        if ui.button("Clear").clicked() {
            step.weights.clear();
        }
    });
    step.weights.retain(|_, weight| *weight > 0f32);
    ui.weak(format!(
        "{} of {len} colors weighted · paint on the palette with W, right button clears",
        step.weights.len()
    ));
}
