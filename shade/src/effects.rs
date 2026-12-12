//! The extra palettes of a PLAYPAL: the layout, which palette is shown, and
//! each effect's settings for the whole palette or for single ranges

use std::path::Path;

use eframe::egui;
use indexmap::IndexMap;
use palettecore::palette_edit::{
    EffectCurve, EffectOperation, Effects, End, HuePath, Interpolation, OperationKind, PlaypalLayout,
};
use palettecore::color::OklchColor;
use palettecore_widgets::{edit_oklch_rgb8, get_oklch_color32};

use crate::app::ERROR_COLOR;
use crate::model::Model;
use crate::player::{Player, show_player};

/// What the panel asks the window to do
pub enum EffectsAction {
    /// Write the PLAYPAL; true asks for a file first
    Export(bool),
}

pub fn show_effects(
    ui: &mut egui::Ui,
    model: &mut Model,
    player: &mut Player,
    output: Option<&Path>,
) -> Option<EffectsAction> {
    show_layout(ui, model);
    let Some(effects) = &model.effects else {
        model.played_palette = None;
        ui.weak("Choose a layout to make the extra palettes of a PLAYPAL, which the game shows for pain, pickups and powerups.");
        return None;
    };
    let layout = effects.layout;
    let count = layout.get_palette_count();
    model.shown_palette = model.shown_palette.min(count - 1);
    if model.selected_effect.is_none_or(|effect| layout.get_group(effect).is_none()) {
        model.selected_effect = layout.get_groups().first().map(|group| group.effect);
    }
    show_palette_choice(ui, model, layout);
    if let Some(effects) = &mut model.effects {
        ui.checkbox(&mut effects.skip_unused, "Skip unused palettes").on_hover_text(
            "spread damage, pickup and poison over the palettes the games show, leaving out their first, \
             which they never pick; it repeats the first shown one. Off, the game's settings give the game's palettes",
        );
    }
    let action = show_export(ui, output);
    ui.separator();
    show_player(ui, player, layout);
    model.played_palette = player.get_palette();
    ui.separator();
    show_list(ui, model, layout);
    ui.separator();
    egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
        show_editor(ui, model);
        for problem in &model.effect_problems {
            ui.colored_label(ERROR_COLOR, problem);
        }
    });
    action
}

fn show_layout(ui: &mut egui::Ui, model: &mut Model) {
    ui.horizontal(|ui| {
        ui.label("Layout");
        let current = model.effects.as_ref().map(|effects| effects.layout);
        egui::ComboBox::from_id_salt("playpal layout")
            .selected_text(current.map_or("none", PlaypalLayout::get_name))
            .show_ui(ui, |ui| {
                if ui.selectable_label(current.is_none(), "none").clicked() {
                    model.effects = None;
                }
                for layout in PlaypalLayout::ALL {
                    if ui.selectable_label(current == Some(layout), layout.get_name()).clicked() {
                        match &mut model.effects {
                            Some(effects) => effects.layout = layout,
                            None => model.effects = Some(Effects::new(layout)),
                        }
                    }
                }
            })
            .response
            .on_hover_text("which palettes the PLAYPAL holds; settings of effects another layout has are kept");
    });
}

/// What a PLAYPAL palette is for
fn describe_palette(layout: PlaypalLayout, palette: usize) -> String {
    match layout.get_palette_effect(palette) {
        None => "normal (the result)".to_string(),
        Some((group, _)) if group.count == 1 => group.effect.get_name().to_string(),
        Some((group, position)) => {
            let mut text = format!("{} {} of {}", group.effect.get_name(), position + 1, group.count);
            if position < group.unused {
                text += " · never shown by the games";
            }
            text
        }
    }
}

fn show_palette_choice(ui: &mut egui::Ui, model: &mut Model, layout: PlaypalLayout) {
    let last = layout.get_palette_count() - 1;
    ui.horizontal(|ui| {
        ui.label("Palette");
        if ui.small_button("◀").on_hover_text("the palette before").clicked() {
            model.shown_palette = model.shown_palette.checked_sub(1).unwrap_or(last);
        }
        ui.add(egui::DragValue::new(&mut model.shown_palette).range(0..=last))
            .on_hover_text("the palette the grid, strips and previews show");
        if ui.small_button("▶").on_hover_text("the palette after").clicked() {
            model.shown_palette = (model.shown_palette + 1) % (last + 1);
        }
        ui.label(describe_palette(layout, model.shown_palette));
    });
}

fn show_export(ui: &mut egui::Ui, output: Option<&Path>) -> Option<EffectsAction> {
    let mut action = None;
    ui.horizontal(|ui| {
        let name = output.and_then(Path::file_name).map(|name| name.to_string_lossy().to_string());
        let label = match &name {
            Some(name) => format!("Export {name}"),
            None => "Export PLAYPAL…".to_string(),
        };
        if ui
            .button(label)
            .on_hover_text("write every palette as a PLAYPAL: in a WAD when the file ends in .wad, otherwise the bare lump")
            .clicked()
        {
            action = Some(EffectsAction::Export(false));
        }
        if name.is_some() && ui.button("Export as…").clicked() {
            action = Some(EffectsAction::Export(true));
        }
    });
    action
}

fn show_list(ui: &mut egui::Ui, model: &mut Model, layout: PlaypalLayout) {
    let Some(effects) = &model.effects else {
        return;
    };
    let mut chosen = None;
    for group in layout.get_groups() {
        let palettes = match group.count {
            1 => format!("palette {}", group.first),
            count => format!("palettes {}–{}", group.first, group.first + count - 1),
        };
        let own = effects.settings.get(&group.effect).is_some_and(|settings| !settings.is_empty());
        let text = format!("{} · {palettes}{}", group.effect.get_name(), if own { "  ●" } else { "" });
        let response = ui.selectable_label(model.selected_effect == Some(group.effect), text);
        if response.on_hover_text("● the effect differs from the game's").clicked() {
            chosen = Some(*group);
        }
    }
    // The effect's strongest palette shows best what is being edited
    if let Some(group) = chosen {
        model.selected_effect = Some(group.effect);
        model.shown_palette = group.first + group.count - 1;
    }
}

fn show_editor(ui: &mut egui::Ui, model: &mut Model) {
    let (Some(effects), Some(effect)) = (&mut model.effects, model.selected_effect) else {
        return;
    };
    let Some(group) = effects.layout.get_group(effect) else {
        return;
    };
    let range = model
        .selected
        .and_then(|range| model.definitions.get(range))
        .map(|definition| definition.name.clone());
    ui.horizontal_wrapped(|ui| {
        ui.label("Settings for");
        if ui.selectable_label(!model.edit_range_effect, "every color").clicked() {
            model.edit_range_effect = false;
        }
        match &range {
            Some(name) => {
                if ui
                    .selectable_label(model.edit_range_effect, name)
                    .on_hover_text("the selected range's core colors, overriding the settings for every color")
                    .clicked()
                {
                    model.edit_range_effect = true;
                }
            }
            None => {
                ui.weak("(select a range to override them)");
            }
        }
    });
    let settings = effects.settings.get(&effect);
    let own_ranges: Vec<String> = settings.map(|settings| settings.ranges.keys().cloned().collect()).unwrap_or_default();
    if !own_ranges.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.weak("Ranges with their own:");
            for name in &own_ranges {
                let position = model.definitions.iter().position(|definition| definition.name == *name);
                match position {
                    Some(position) => {
                        if ui.small_button(name).on_hover_text("select this range").clicked() {
                            model.selected = Some(position);
                            model.edit_range_effect = true;
                        }
                    }
                    None => {
                        ui.colored_label(ERROR_COLOR, name).on_hover_text("no range of this name");
                    }
                }
            }
        });
    }
    ui.separator();
    let scope = range.filter(|_| model.edit_range_effect);
    // What applies where the entry has no stack of its own
    let (base, from) = match &scope {
        Some(_) => (effects.resolve(effect, None), "From every color's operations"),
        None => (effect.get_built_in(), "The game's operations"),
    };
    // The palettes the gradient is spread over
    let count = effects.get_place(group, 0).1;
    let names: Vec<&str> = model.definitions.iter().map(|definition| definition.name.as_str()).collect();
    let settings = effects.settings.entry(effect).or_default();
    let mut own = match &scope {
        Some(name) => settings.ranges.get(name).cloned(),
        None => settings.default.clone(),
    };
    let (label, hint) = match &scope {
        Some(name) => (
            format!("Own operations for {name}"),
            "a stack for this range's core colors, in place of the one for every color",
        ),
        None => (
            "Change the game's operations".to_string(),
            "a stack for every color, in place of the game's",
        ),
    };
    let mut set = own.is_some();
    if ui.checkbox(&mut set, label).on_hover_text(hint).changed() {
        own = set.then(|| base.clone());
    }
    let id = egui::Id::unique(("effect stack", effect, &scope));
    match &mut own {
        Some(stack) => edit_stack(ui, stack, count, id),
        None => {
            ui.weak(format!("{from}:"));
            for (position, operation) in base.iter().enumerate() {
                ui.weak(describe_operation(position, operation, count));
            }
            if base.is_empty() {
                ui.weak("none: the colors stay as they are");
            }
        }
    }
    match &scope {
        Some(name) => match own {
            Some(stack) if settings.ranges.contains_key(name) => settings.ranges[name] = stack,
            Some(stack) => {
                settings.ranges.insert(name.clone(), stack);
                sort_ranges(&mut settings.ranges, &names);
            }
            None => {
                settings.ranges.shift_remove(name);
            }
        },
        None => settings.default = own,
    }
    effects.settings.retain(|_, settings| !settings.is_empty());
}

/// Ranges in the order of their definitions; unknown names after them
fn sort_ranges(ranges: &mut IndexMap<String, Vec<EffectOperation>>, names: &[&str]) {
    let get_position = |name: &str| names.iter().position(|other| *other == name).unwrap_or(usize::MAX);
    ranges.sort_by(|a, _, b, _| get_position(a).cmp(&get_position(b)));
}

enum Move {
    Up,
    Down,
    Remove,
}

/// The operations, applied in order, each with its settings
fn edit_stack(ui: &mut egui::Ui, stack: &mut Vec<EffectOperation>, count: usize, id: egui::Id) {
    let mut moved = None;
    let len = stack.len();
    for (position, operation) in stack.iter_mut().enumerate() {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.strong(format!("{}.", position + 1));
                let kind = operation.get_kind();
                egui::ComboBox::from_id_salt(id.with(("kind", position)))
                    .selected_text(kind.map_or("—", OperationKind::get_name))
                    .show_ui(ui, |ui| {
                        for choice in OperationKind::ALL {
                            if ui.selectable_label(kind == Some(choice), choice.get_name()).clicked() {
                                match kind {
                                    Some(_) => operation.set_kind(choice),
                                    None => operation.last = End::create(choice),
                                }
                            }
                        }
                    })
                    .response
                    .on_hover_text(KIND_HINT);
                if ui.add_enabled(position > 0, egui::Button::new("▲").small()).clicked() {
                    moved = Some((position, Move::Up));
                }
                if ui.add_enabled(position + 1 < len, egui::Button::new("▼").small()).clicked() {
                    moved = Some((position, Move::Down));
                }
                if ui.small_button("✕").on_hover_text("remove this operation").clicked() {
                    moved = Some((position, Move::Remove));
                }
            });
            edit_operation(ui, operation, count, id.with(position));
        });
    }
    match moved {
        Some((position, Move::Up)) => stack.swap(position, position - 1),
        Some((position, Move::Down)) => stack.swap(position, position + 1),
        Some((position, Move::Remove)) => {
            stack.remove(position);
        }
        None => (),
    }
    if stack.is_empty() {
        ui.weak("No operations: the colors stay as they are.");
    }
    ui.menu_button("Add operation", |ui| {
        for kind in OperationKind::ALL {
            if ui.button(kind.get_name()).on_hover_text(describe_kind_of(kind)).clicked() {
                let mut operation = EffectOperation::new(kind);
                // A single palette has only a target
                if count == 1 {
                    (operation.first, operation.last) = (operation.last, End::Derived);
                }
                stack.push(operation);
                ui.close();
            }
        }
    });
}

const KIND_HINT: &str = "what the operation does; changing it keeps the amounts";

fn describe_kind_of(kind: OperationKind) -> &'static str {
    match kind {
        OperationKind::Mix => "towards a target color, along the interpolation",
        OperationKind::Hue => "turns the Oklch hue",
        OperationKind::HueMix => "turns the Oklch hue towards a target hue, keeping lightness and chroma",
        OperationKind::Lightness => "multiplies and adds to perceived lightness, keeping chroma and hue",
        OperationKind::Chroma => "multiplies the Oklch chroma",
        OperationKind::Multiply => "multiplies each channel by a filter color, as seen through tinted glass",
    }
}

fn edit_operation(ui: &mut egui::Ui, operation: &mut EffectOperation, count: usize, id: egui::Id) {
    let kind = operation.get_kind();
    let first_target = operation.get_target(0, count);
    let last_target = operation.get_target(count - 1, count);
    egui::Grid::new(id.with("fields")).num_columns(2).show(ui, |ui| {
        if count == 1 {
            ui.label("Target");
            let end = match operation.first {
                End::Derived => &mut operation.last,
                _ => &mut operation.first,
            };
            ui.vertical(|ui| edit_end(ui, end, None, first_target, kind, id.with("first")));
            ui.end_row();
        } else {
            let derived_hint = "derived: on the gradient from the normal palette, before the first palette, through the other end";
            let (first_derived, last_derived) = (operation.first == End::Derived, operation.last == End::Derived);
            ui.label("First").on_hover_text(derived_hint);
            ui.vertical(|ui| edit_end(ui, &mut operation.first, Some(!last_derived), first_target, kind, id.with("first")));
            ui.end_row();
            ui.label("Last").on_hover_text(derived_hint);
            ui.vertical(|ui| edit_end(ui, &mut operation.last, Some(!first_derived), last_target, kind, id.with("last")));
            ui.end_row();
            ui.label("Curve")
                .on_hover_text("how the palettes are spread between the first and last, or from the normal palette when an end is derived");
            edit_curve(ui, &mut operation.curve);
            ui.end_row();
        }
        if kind.is_some_and(OperationKind::is_blended) {
            ui.label("Interpolation").on_hover_text("the path each color takes towards its target");
            ui.vertical(|ui| edit_interpolation(ui, &mut operation.interpolation));
            ui.end_row();
        }
        if kind == Some(OperationKind::HueMix) {
            ui.label("Hue path").on_hover_text("which way round the circle each hue turns towards the target");
            let mut path = operation.interpolation.get_hue_path();
            ui.horizontal(|ui| {
                for choice in [HuePath::Shorter, HuePath::Longer, HuePath::Increasing, HuePath::Decreasing] {
                    ui.selectable_value(&mut path, choice, get_hue_path_name(choice));
                }
            });
            if path != operation.interpolation.get_hue_path() {
                operation.interpolation = Interpolation::Oklch { hue: path };
            }
            ui.end_row();
        }
    });
}

fn get_hex(color: [u8; 3]) -> String {
    let [red, green, blue] = color;
    format!("#{red:02x}{green:02x}{blue:02x}")
}

/// A set end's setting and amount
fn describe_end(end: &End) -> String {
    let amount = end.get_amount().unwrap_or(0f32);
    match end {
        End::Derived => "derived".to_string(),
        End::Mix { color, .. } => format!("{} by {amount:.3}", get_hex(*color)),
        End::Hue { degrees, .. } => format!("{degrees:+.1}° by {amount:.3}"),
        End::HueMix { hue, .. } => format!("to {hue:.1}° by {amount:.3}"),
        End::Lightness { scale, add, .. } => format!("×{scale:.2} {add:+.1} by {amount:.3}"),
        End::Chroma { scale, .. } => format!("×{scale:.2} by {amount:.3}"),
        End::Multiply { color, .. } => format!("{} by {amount:.3}", get_hex(*color)),
    }
}

/// An operation in one line, for stacks that are not edited
fn describe_operation(position: usize, operation: &EffectOperation, count: usize) -> String {
    let kind = operation.get_kind().map_or("—", OperationKind::get_name);
    let describe = |end: &End, target: Option<End>| match (end, target) {
        (End::Derived, Some(target)) => format!("derived ({})", describe_end(&target)),
        _ => describe_end(end),
    };
    let mut text = match count {
        1 => format!("{}. {kind}: {}", position + 1, describe(&operation.first, operation.get_target(0, 1))),
        _ => format!(
            "{}. {kind}: first {}, last {}",
            position + 1,
            describe(&operation.first, operation.get_target(0, count)),
            describe(&operation.last, operation.get_target(count - 1, count)),
        ),
    };
    if count > 1 && operation.curve != EffectCurve::Linear {
        text += &format!(", {}", describe_curve(&operation.curve));
    }
    if operation.get_kind().is_some_and(OperationKind::is_blended) && operation.interpolation != Interpolation::Srgb {
        text += &format!(", {}", describe_interpolation(&operation.interpolation));
    }
    if operation.get_kind() == Some(OperationKind::HueMix) && operation.interpolation.get_hue_path() != HuePath::Shorter {
        text += &format!(", the {}", get_hue_path_name(operation.interpolation.get_hue_path()));
    }
    text
}

fn describe_curve(curve: &EffectCurve) -> String {
    match curve {
        EffectCurve::Linear => "linear".to_string(),
        EffectCurve::Gamma { exponent } => format!("gamma {exponent:.2}"),
    }
}

fn get_hue_path_name(path: HuePath) -> &'static str {
    match path {
        HuePath::Shorter => "shorter way",
        HuePath::Longer => "longer way",
        HuePath::Increasing => "increasing",
        HuePath::Decreasing => "decreasing",
    }
}

fn describe_interpolation(interpolation: &Interpolation) -> String {
    match interpolation {
        Interpolation::Srgb => "sRGB".to_string(),
        Interpolation::Oklab => "Oklab".to_string(),
        Interpolation::Oklch { hue } => format!("Oklch, hue the {}", get_hue_path_name(*hue)),
    }
}

/// An end as derived or set; `can_derive` is None where an end cannot be
/// derived, and false while the other end is derived. Setting a derived
/// end starts from what it gave.
fn edit_end(
    ui: &mut egui::Ui,
    end: &mut End,
    can_derive: Option<bool>,
    target: Option<End>,
    kind: Option<OperationKind>,
    id: egui::Id,
) {
    if let Some(can_derive) = can_derive {
        ui.horizontal(|ui| {
            let derived = *end == End::Derived;
            if ui
                .add_enabled(can_derive || derived, egui::Button::selectable(derived, "Derived"))
                .on_disabled_hover_text("the other end is derived")
                .clicked()
            {
                *end = End::Derived;
            }
            if ui.selectable_label(!derived, "Set").clicked() && derived {
                *end = target.unwrap_or_else(|| End::create(kind.unwrap_or(OperationKind::Mix)));
            }
        });
    }
    let amount_hint = "0 leaves each color as it is, 1 applies the operation in full";
    match end {
        End::Derived => {
            if let Some(target) = target {
                ui.weak(describe_end(&target));
            }
            return;
        }
        End::Mix { color, .. } | End::Multiply { color, .. } => {
            edit_oklch_rgb8(ui, id, color);
        }
        End::Hue { degrees, .. } => {
            ui.horizontal(|ui| {
                ui.label("Degrees");
                ui.add(egui::DragValue::new(degrees).range(-360f32..=360f32).speed(0.5).fixed_decimals(1).suffix("°"));
            });
        }
        End::HueMix { hue, .. } => {
            ui.horizontal(|ui| {
                ui.label("Hue");
                let swatch = OklchColor { l: 0.7, c: 0.12, h: *hue };
                let (rect, _) = ui.allocate_exact_size(egui::vec2(18f32, 18f32), egui::Sense::hover());
                ui.painter().rect_filled(rect, 3f32, get_oklch_color32(swatch));
                ui.add(egui::DragValue::new(hue).range(0f32..=360f32).speed(0.5).fixed_decimals(1).suffix("°"))
                    .on_hover_text("the Oklch hue colors turn towards; the swatch shows it at a middle lightness");
            });
        }
        End::Lightness { scale, add, .. } => {
            ui.horizontal(|ui| {
                ui.label("Scale");
                ui.add(egui::DragValue::new(scale).range(0f32..=4f32).speed(0.01).fixed_decimals(2)).on_hover_text(
                    "multiplies perceived lightness: 2 doubles it; colors that cannot get that light \
                     keep their chroma and hue and become as light as they can",
                );
            });
            ui.horizontal(|ui| {
                ui.label("Add");
                ui.add(egui::DragValue::new(add).range(-100f32..=100f32).speed(0.2).fixed_decimals(1))
                    .on_hover_text("to perceived lightness, on its scale of 0 to 100");
            });
        }
        End::Chroma { scale, .. } => {
            ui.horizontal(|ui| {
                ui.label("Scale");
                ui.add(egui::DragValue::new(scale).range(0f32..=4f32).speed(0.01).fixed_decimals(2))
                    .on_hover_text("0 gives gray, 1 keeps the chroma, 2 doubles it");
            });
        }
    }
    if let End::Mix { amount, .. }
    | End::Hue { amount, .. }
    | End::HueMix { amount, .. }
    | End::Lightness { amount, .. }
    | End::Chroma { amount, .. }
    | End::Multiply { amount, .. } = end
    {
        ui.horizontal(|ui| {
            ui.label("Amount");
            ui.add(egui::Slider::new(amount, 0f32..=1f32).fixed_decimals(3)).on_hover_text(amount_hint);
        });
    }
}

fn edit_curve(ui: &mut egui::Ui, curve: &mut EffectCurve) {
    ui.horizontal(|ui| {
        if ui.selectable_label(*curve == EffectCurve::Linear, "Linear").clicked() {
            *curve = EffectCurve::Linear;
        }
        let gamma = matches!(curve, EffectCurve::Gamma { .. });
        if ui
            .selectable_label(gamma, "Gamma")
            .on_hover_text("below 1 the effect builds up quickly at first, above 1 slowly")
            .clicked()
            && !gamma
        {
            *curve = EffectCurve::Gamma { exponent: 2f32 };
        }
        if let EffectCurve::Gamma { exponent } = curve {
            ui.add(egui::DragValue::new(exponent).speed(0.01).range(0.05..=10f64).fixed_decimals(2));
        }
    });
}

fn edit_interpolation(ui: &mut egui::Ui, interpolation: &mut Interpolation) {
    ui.horizontal(|ui| {
        if ui
            .selectable_label(*interpolation == Interpolation::Srgb, "sRGB")
            .on_hover_text("a straight mix of the 8-bit values, as the games' palettes were made")
            .clicked()
        {
            *interpolation = Interpolation::Srgb;
        }
        if ui
            .selectable_label(*interpolation == Interpolation::Oklab, "Oklab")
            .on_hover_text("a straight line that looks even; colors of opposite hues pass through gray")
            .clicked()
        {
            *interpolation = Interpolation::Oklab;
        }
        let oklch = matches!(interpolation, Interpolation::Oklch { .. });
        if ui
            .selectable_label(oklch, "Oklch")
            .on_hover_text("lightness and chroma move evenly while the hue turns, keeping colors saturated")
            .clicked()
            && !oklch
        {
            *interpolation = Interpolation::Oklch { hue: HuePath::Shorter };
        }
    });
    if let Interpolation::Oklch { hue } = interpolation {
        ui.horizontal(|ui| {
            ui.label("Hue");
            for path in [HuePath::Shorter, HuePath::Longer, HuePath::Increasing, HuePath::Decreasing] {
                ui.selectable_value(hue, path, get_hue_path_name(path));
            }
        });
    }
}
