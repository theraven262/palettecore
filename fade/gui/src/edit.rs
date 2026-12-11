//! The list of ranges and the editor of the selected range's settings

use eframe::egui::{self, Color32, ComboBox, DragValue, RichText, Sense, Vec2};
use pal_fade::colormap::FADE_ROWS;
use pal_fade::settings::{Falloff, FogCurve, FogSetting, RangeFade, Stop, StopTarget};
use palettecore::color::OklchColor;
use palettecore_widgets::edit_oklch;

use crate::document::{Document, Loaded};

pub const ERROR_COLOR: Color32 = Color32::from_rgb(230, 90, 90);
/// Marks a range that sets something of its own
const OWN_MARK: &str = "●";

/// Default, then every range with a mark where it sets something, then
/// settings of ranges the definitions do not have; returns a range whose
/// settings are to be removed
pub fn show_list(ui: &mut egui::Ui, document: &Document, loaded: &Loaded, selected: &mut Option<String>) -> Option<String> {
    let mut removed = None;
    // Content wider than the panel scrolls rather than widening it
    egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
        ui.selectable_value(selected, None, RichText::new("Default").strong())
            .on_hover_text("settings of every range that does not set its own");
        ui.separator();
        for (position, name) in loaded.names.iter().enumerate() {
            let own = document.ranges.get(name);
            let text = match own {
                Some(_) => format!("{name} {OWN_MARK}"),
                None => name.clone(),
            };
            let response = ui.horizontal(|ui| {
                let color = loaded.colors[get_middle_index(loaded, position)];
                paint_swatch(ui, color);
                ui.selectable_value(selected, Some(name.clone()), text)
            });
            if let Some(fade) = own {
                response.inner.on_hover_text(describe_own(fade));
            }
        }
        let missing: Vec<&String> = document.ranges.keys().filter(|name| !loaded.names.contains(name)).collect();
        if !missing.is_empty() {
            ui.separator();
            ui.colored_label(ERROR_COLOR, "Not in the range definitions:");
            for name in missing {
                ui.horizontal(|ui| {
                    ui.colored_label(ERROR_COLOR, name);
                    if ui.small_button("Remove").clicked() {
                        removed = Some(name.clone());
                    }
                });
            }
        }
    });
    removed
}

/// The index of a range's color of middle lightness, to show the range by
fn get_middle_index(loaded: &Loaded, range: usize) -> usize {
    let mut members: Vec<usize> = (0..loaded.range_of.len()).filter(|index| loaded.range_of[*index] == range).collect();
    members.sort_by(|a, b| loaded.lightness[*a].total_cmp(&loaded.lightness[*b]));
    members.get(members.len() / 2).copied().unwrap_or_default()
}

pub fn paint_swatch(ui: &mut egui::Ui, color: Color32) {
    let size = ui.text_style_height(&egui::TextStyle::Body);
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    ui.painter().rect_filled(rect.shrink(1f32), 2f32, color);
}

fn describe_own(fade: &RangeFade) -> String {
    let mut parts = vec![];
    if let Some(falloff) = &fade.falloff {
        parts.push(format!("falloff: {}", describe_falloff(falloff)));
    }
    if let Some(stops) = &fade.stops {
        parts.push(format!("stops: {}", describe_stops(stops)));
    }
    if let Some(range) = &fade.invuln_range {
        parts.push(format!("invulnerability: {range}"));
    }
    if let Some(fog) = &fade.fog {
        parts.push(format!("fog: {}", describe_fog(fog)));
    }
    parts.join("\n")
}

pub fn describe_falloff(falloff: &Falloff) -> String {
    match falloff {
        Falloff::Fullbright => "Fullbright".to_string(),
        Falloff::Linear => "Linear".to_string(),
        Falloff::Gamma { exponent } => format!("Gamma, exponent {exponent}"),
        Falloff::Light { exponent } => format!("Light, exponent {exponent}"),
    }
}

pub fn describe_target(target: &StopTarget) -> String {
    match target {
        StopTarget::Range(name) => name.clone(),
        StopTarget::Index(index) => format!("index {index}"),
    }
}

fn describe_stops(stops: &[Stop]) -> String {
    match stops.is_empty() {
        true => "none".to_string(),
        false => stops
            .iter()
            .map(|stop| format!("below {} → {}", stop.at, describe_target(&stop.to)))
            .collect::<Vec<_>>()
            .join(", "),
    }
}

/// Edits the settings of the selected range, or the defaults when None
pub fn show_entry(ui: &mut egui::Ui, document: &mut Document, selected: Option<&str>, loaded: &Loaded) {
    let mut fade = document.get_fade(selected);
    let original = fade.clone();
    // What applies where the entry sets nothing
    let (inherited, source) = match selected {
        Some(_) => (document.default.clone(), "from the defaults"),
        None => (RangeFade::default(), "built in"),
    };
    let own_label = match selected {
        Some(_) => "own",
        None => "set",
    };
    match selected {
        Some(name) => ui.heading(name),
        None => ui.heading("Default"),
    };
    match selected {
        Some(_) => ui.weak("Settings this range does not set come from the defaults."),
        None => ui.weak("Settings of every range that does not set its own."),
    };
    ui.add_space(6f32);

    let inherited_falloff = inherited.falloff.unwrap_or(Falloff::Linear);
    show_field(ui, "Falloff", own_label, &mut fade.falloff, inherited_falloff, |ui, falloff| {
        edit_falloff(ui, falloff)
    })
    .unwrap_or_else(|| {
        ui.weak(format!("{source}: {}", describe_falloff(&inherited_falloff)));
    });
    ui.add_space(6f32);

    let inherited_stops = inherited.stops.clone().unwrap_or_default();
    show_field(ui, "Stops", own_label, &mut fade.stops, inherited_stops.clone(), |ui, stops| {
        edit_stops(ui, stops, loaded)
    })
    .unwrap_or_else(|| {
        ui.weak(format!("{source}: {}", describe_stops(&inherited_stops)));
    });
    ui.add_space(6f32);

    // Built in, a range inverts into itself
    let itself = selected.map(str::to_string).or_else(|| loaded.names.first().cloned()).unwrap_or_default();
    let inherited_invuln = inherited.invuln_range.clone();
    show_field(
        ui,
        "Invulnerability",
        own_label,
        &mut fade.invuln_range,
        inherited_invuln.clone().unwrap_or(itself),
        |ui, name| {
            ui.horizontal(|ui| {
                ui.label("inverts into");
                edit_range_name(ui, "invuln", name, &loaded.names);
            });
        },
    )
    .unwrap_or_else(|| {
        let range = inherited_invuln.unwrap_or_else(|| "the range itself".to_string());
        ui.weak(format!("{source}: inverts into {range}"));
    });

    ui.add_space(6f32);

    let inherited_fog = inherited.fog.unwrap_or(FogSetting::Off);
    show_field(ui, "Fog", own_label, &mut fade.fog, inherited_fog, edit_fog).unwrap_or_else(|| {
        ui.weak(format!("{source}: {}", describe_fog(&inherited_fog)));
    });

    if fade != original {
        document.set_fade(selected, fade, &loaded.names);
    }
}

pub fn describe_fog(fog: &FogSetting) -> String {
    match fog {
        FogSetting::Off => "off".to_string(),
        FogSetting::Fog { color, start, end, curve } => {
            let curve = match curve {
                FogCurve::Linear => "linear".to_string(),
                FogCurve::Gamma { exponent } => format!("gamma {exponent}"),
            };
            format!(
                "oklch({:.2} {:.3} {:.0}) from row {start} to row {end}, {curve}",
                color.l, color.c, color.h
            )
        }
    }
}

/// Off, or the fog's color, rows and curve; the fog shows in the fog map
fn edit_fog(ui: &mut egui::Ui, fog: &mut FogSetting) {
    let is_on = matches!(fog, FogSetting::Fog { .. });
    ui.horizontal(|ui| {
        if ui.selectable_label(!is_on, "Off").on_hover_text("no fog, as for colors of lights").clicked() {
            *fog = FogSetting::Off;
        }
        if ui.selectable_label(is_on, "Fog").clicked() && !is_on {
            *fog = FogSetting::Fog {
                color: OklchColor { l: 0.6, c: 0f32, h: 0f32 },
                start: 8,
                end: FADE_ROWS - 1,
                curve: FogCurve::Linear,
            };
        }
    });
    let FogSetting::Fog { color, start, end, curve } = fog else {
        return;
    };
    edit_oklch(ui, color);
    ui.horizontal(|ui| {
        ui.label("from row");
        ui.add(DragValue::new(start).range(0..=*end))
            .on_hover_text("the last row without fog");
        ui.label("to row");
        ui.add(DragValue::new(end).range(*start..=FADE_ROWS - 1))
            .on_hover_text("the first row entirely of the fog color");
    });
    ui.horizontal(|ui| {
        let is_gamma = matches!(curve, FogCurve::Gamma { .. });
        ComboBox::from_id_salt("fog curve")
            .selected_text(if is_gamma { "Gamma" } else { "Linear" })
            .show_ui(ui, |ui| {
                if ui.selectable_label(!is_gamma, "Linear").on_hover_text("thickens evenly").clicked() {
                    *curve = FogCurve::Linear;
                }
                if ui
                    .selectable_label(is_gamma, "Gamma")
                    .on_hover_text("below 1 thickens quickly at first, above 1 slowly")
                    .clicked()
                    && !is_gamma
                {
                    *curve = FogCurve::Gamma { exponent: 0.5 };
                }
            });
        if let FogCurve::Gamma { exponent } = curve {
            ui.add(DragValue::new(exponent).speed(0.005).range(0.01..=10f32).prefix("exponent "));
        }
    });
}

/// A setting with a checkbox that makes it the entry's own, starting from
/// what applied before; returns None when the entry does not set it, for
/// the caller to say what applies instead
fn show_field<T: Clone>(
    ui: &mut egui::Ui,
    name: &str,
    own_label: &str,
    value: &mut Option<T>,
    inherited: T,
    edit: impl FnOnce(&mut egui::Ui, &mut T),
) -> Option<()> {
    let mut own = value.is_some();
    ui.horizontal(|ui| {
        ui.strong(name);
        ui.checkbox(&mut own, own_label);
    });
    match (own, value.is_some()) {
        (true, false) => *value = Some(inherited),
        (false, true) => *value = None,
        _ => (),
    }
    let value = value.as_mut()?;
    edit(ui, value);
    Some(())
}

fn edit_falloff(ui: &mut egui::Ui, falloff: &mut Falloff) {
    let exponent = match falloff {
        Falloff::Gamma { exponent } | Falloff::Light { exponent } => *exponent,
        _ => 1f32,
    };
    let choices = [
        (Falloff::Fullbright, "Fullbright", "never darkens"),
        (Falloff::Linear, "Linear", "darkens lightness evenly from row to row"),
        (
            Falloff::Gamma { exponent },
            "Gamma",
            "darkens lightness by the row's position raised to the exponent",
        ),
        (
            Falloff::Light { exponent },
            "Light",
            "dims light rather than lightness: exponent 1 is vanilla Doom, lower keeps far rows brighter, 0.45 is physical dimming",
        ),
    ];
    ui.horizontal(|ui| {
        let current = choices
            .iter()
            .find(|(choice, _, _)| std::mem::discriminant(choice) == std::mem::discriminant(falloff))
            .map(|(_, name, _)| *name)
            .unwrap_or_default();
        ComboBox::from_id_salt("falloff").selected_text(current).show_ui(ui, |ui| {
            for (choice, name, description) in choices {
                let chosen = std::mem::discriminant(&choice) == std::mem::discriminant(falloff);
                if ui.selectable_label(chosen, name).on_hover_text(description).clicked() && !chosen {
                    *falloff = choice;
                }
            }
        });
        if let Falloff::Gamma { exponent } | Falloff::Light { exponent } = falloff {
            ui.add(DragValue::new(exponent).speed(0.005).range(0.01..=10f32).prefix("exponent "));
        }
    });
}

fn edit_stops(ui: &mut egui::Ui, stops: &mut Vec<Stop>, loaded: &Loaded) {
    let mut removed = None;
    let last_index = loaded.colors.len().saturating_sub(1);
    for (position, stop) in stops.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            ui.label("below");
            ui.add(DragValue::new(&mut stop.at).speed(0.25).range(0f32..=150f32).max_decimals(1))
                .on_hover_text("darkened colors with a perceived lightness below this come from the target");
            ui.label("→");
            let is_range = matches!(stop.to, StopTarget::Range(_));
            ComboBox::from_id_salt(("target kind", position))
                .width(60f32)
                .selected_text(if is_range { "range" } else { "index" })
                .show_ui(ui, |ui| {
                    if ui.selectable_label(is_range, "range").clicked() && !is_range {
                        stop.to = StopTarget::Range(loaded.names.first().cloned().unwrap_or_default());
                    }
                    if ui.selectable_label(!is_range, "index").clicked() && is_range {
                        stop.to = StopTarget::Index(0);
                    }
                });
            match &mut stop.to {
                StopTarget::Range(name) => edit_range_name(ui, ("stop range", position), name, &loaded.names),
                StopTarget::Index(index) => {
                    ui.add(DragValue::new(index).range(0..=last_index));
                    if let Some(color) = loaded.colors.get(*index) {
                        paint_swatch(ui, *color);
                    }
                }
            }
            if ui.small_button("✕").on_hover_text("remove the stop").clicked() {
                removed = Some(position);
            }
        });
    }
    if let Some(position) = removed {
        stops.remove(position);
    }
    if ui.button("Add stop").on_hover_text("a new stop below the lowest one").clicked() {
        let lowest = stops.iter().map(|stop| stop.at).fold(None, |lowest: Option<f32>, at| Some(lowest.map_or(at, |lowest| lowest.min(at))));
        let at = lowest.map_or(20f32, |lowest| (lowest / 2f32).round());
        stops.push(Stop {
            at,
            to: StopTarget::Index(0),
        });
    }
}

fn edit_range_name(ui: &mut egui::Ui, id: impl std::hash::Hash + std::fmt::Debug, name: &mut String, names: &[String]) {
    let text = match names.contains(name) {
        true => RichText::new(name.as_str()),
        false => RichText::new(format!("{name} (no such range)")).color(ERROR_COLOR),
    };
    ComboBox::from_id_salt(id).selected_text(text).show_ui(ui, |ui| {
        for other in names {
            ui.selectable_value(name, other.clone(), other);
        }
    });
}
