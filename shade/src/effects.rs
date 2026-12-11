//! The extra palettes of a PLAYPAL: the layout, which palette is shown, and
//! each effect's settings for the whole palette or for single ranges

use std::path::Path;

use eframe::egui;
use indexmap::IndexMap;
use palettecore::palette_edit::{
    Effect, EffectCurve, EffectFields, Effects, End, HuePath, Interpolation, PlaypalLayout, ResolvedEffect, Target,
};
use palettecore_widgets::edit_oklch_rgb8;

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
    // What applies where the entry sets nothing
    let (base, from) = match &scope {
        Some(_) => (effects.resolve(effect, None), "from every color's settings"),
        None => (effect.get_built_in(), "the game's"),
    };
    // The palettes the gradient is spread over
    let count = effects.get_place(group, 0).1;
    let names: Vec<&str> = model.definitions.iter().map(|definition| definition.name.as_str()).collect();
    let settings = effects.settings.entry(effect).or_default();
    let fields = match &scope {
        Some(name) => {
            if !settings.ranges.contains_key(name) {
                settings.ranges.insert(name.clone(), EffectFields::default());
                sort_ranges(&mut settings.ranges, &names);
            }
            &mut settings.ranges[name]
        }
        None => &mut settings.default,
    };
    let id = (effect, scope.clone());
    edit_fields(ui, fields, &base, from, count, id);
    // Entries that set nothing leave the file
    settings.ranges.retain(|_, fields| !fields.is_empty());
    effects.settings.retain(|_, settings| !settings.is_empty());
}

/// Ranges in the order of their definitions; unknown names after them
fn sort_ranges(ranges: &mut IndexMap<String, EffectFields>, names: &[&str]) {
    let get_position = |name: &str| names.iter().position(|other| *other == name).unwrap_or(usize::MAX);
    ranges.sort_by(|a, _, b, _| get_position(a).cmp(&get_position(b)));
}

fn edit_fields(
    ui: &mut egui::Ui,
    fields: &mut EffectFields,
    base: &ResolvedEffect,
    from: &str,
    count: usize,
    id: (Effect, Option<String>),
) {
    // What the ends give with this entry's settings, derived ones included
    let mut current = *base;
    fields.apply_to(&mut current);
    let first_target = current.get_target(0, count);
    let last_target = current.get_target(count - 1, count);
    if count == 1 {
        show_field(
            ui,
            "Target",
            "the color mixed towards, and how far",
            &mut fields.first,
            base.first,
            from,
            |end| describe_end(end, first_target),
            |ui, end| edit_end(ui, end, None, first_target, egui::Id::unique(("effect first", &id))),
        );
    } else {
        let derived_hint = "derived: on the gradient from the normal palette, before the first palette, through the other end";
        let last_derived = current.last == End::Derived;
        let first_derived = current.first == End::Derived;
        show_field(
            ui,
            "First",
            &format!("the first palette's target color and how far towards it; {derived_hint}"),
            &mut fields.first,
            base.first,
            from,
            |end| describe_end(end, first_target),
            |ui, end| {
                edit_end(ui, end, Some(!last_derived), first_target, egui::Id::unique(("effect first", &id)))
            },
        );
        show_field(
            ui,
            "Last",
            &format!("the last palette's target color and how far towards it; {derived_hint}"),
            &mut fields.last,
            base.last,
            from,
            |end| describe_end(end, last_target),
            |ui, end| {
                edit_end(ui, end, Some(!first_derived), last_target, egui::Id::unique(("effect last", &id)))
            },
        );
        show_field(
            ui,
            "Curve",
            "how the palettes are spread between the first and last, or from the normal palette when an end is derived",
            &mut fields.curve,
            base.curve,
            from,
            describe_curve,
            edit_curve,
        );
    }
    show_field(
        ui,
        "Interpolation",
        "the path each color takes towards its target",
        &mut fields.interpolation,
        base.interpolation,
        from,
        describe_interpolation,
        edit_interpolation,
    );
}

/// A setting with a checkbox for whether this entry sets it: checked, it
/// starts from what applied before and is edited; unchecked, what applies
/// is described
#[allow(clippy::too_many_arguments)]
fn show_field<T: Copy>(
    ui: &mut egui::Ui,
    label: &str,
    hint: &str,
    own: &mut Option<T>,
    base: T,
    from: &str,
    describe: impl Fn(&T) -> String,
    edit: impl FnOnce(&mut egui::Ui, &mut T),
) {
    let mut set = own.is_some();
    if ui.checkbox(&mut set, egui::RichText::new(label).strong()).on_hover_text(hint).changed() {
        *own = set.then_some(base);
    }
    ui.indent(label, |ui| match own {
        Some(value) => edit(ui, value),
        None => {
            ui.weak(format!("{from}: {}", describe(&base)));
        }
    });
    ui.add_space(4f32);
}

fn describe_target(target: &Target) -> String {
    let [red, green, blue] = target.color;
    format!("#{red:02x}{green:02x}{blue:02x} by {:.3}", target.amount)
}

/// An end, with what a derived one gives
fn describe_end(end: &End, target: Option<Target>) -> String {
    match (end, target) {
        (End::Target { color, amount }, _) => describe_target(&Target { color: *color, amount: *amount }),
        (End::Derived, Some(target)) => format!("derived, {}", describe_target(&target)),
        (End::Derived, None) => "derived".to_string(),
    }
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
fn edit_end(ui: &mut egui::Ui, end: &mut End, can_derive: Option<bool>, target: Option<Target>, id: egui::Id) {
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
                let target = target.unwrap_or(Target { color: [255, 255, 255], amount: 0f32 });
                *end = End::Target { color: target.color, amount: target.amount };
            }
        });
    }
    match end {
        End::Derived => {
            if let Some(target) = target {
                ui.weak(describe_target(&target));
            }
        }
        End::Target { color, amount } => {
            edit_oklch_rgb8(ui, id, color);
            ui.horizontal(|ui| {
                ui.label("Amount");
                ui.add(egui::Slider::new(amount, 0f32..=1f32).fixed_decimals(3))
                    .on_hover_text("0 keeps each color, 1 gives the target");
            });
        }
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
