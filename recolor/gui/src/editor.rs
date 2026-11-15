//! Forms for editing a node's settings; every function returns whether the
//! value changed

use std::ops::RangeInclusive;
use std::path::Path;

use eframe::egui::{self, Color32, Sense, SliderClamping, Vec2};
use dpal::color_palette::PaletteMapping;
use recolor::pipeline::{Amount, Direction, DitherPattern, Input, MapSource, MirrorAxis, Op, PaintKind};

/// What the forms offer as choices
pub struct Choices<'a> {
    /// Nodes producing images, other than the edited node
    pub images: Vec<&'a str>,
    /// Nodes producing masks, other than the edited node
    pub masks: Vec<&'a str>,
    /// Range names of the palette
    pub ranges: Vec<String>,
    /// Palette colors by index
    pub colors: Vec<[u8; 4]>,
    /// Directory of the pipeline file, which paths are relative to
    pub base_dir: &'a Path,
    /// Declared parameters
    pub params: Vec<String>,
}

pub fn edit_op(ui: &mut egui::Ui, op: &mut Op, choices: &Choices) -> bool {
    let mut changed = false;
    egui::Grid::new("op")
        .num_columns(2)
        .spacing([8f32, 6f32])
        .show(ui, |ui| {
            let mut row = |ui: &mut egui::Ui, label: &str, edit: &mut dyn FnMut(&mut egui::Ui) -> bool| {
                ui.label(label);
                ui.vertical(|ui| changed |= edit(ui));
                ui.end_row();
            };
            match op {
                Op::Load { path } => row(ui, "path", &mut |ui| {
                    ui.horizontal(|ui| {
                        let mut picked = false;
                        if ui.button("File…").clicked()
                            && let Some(file) = rfd::FileDialog::new()
                                .set_directory(choices.base_dir)
                                .add_filter("image", &["png", "bmp", "gif", "tga", "jpg"])
                                .pick_file()
                        {
                            *path = get_relative_path(&file, choices.base_dir);
                            picked = true;
                        }
                        edit_path(ui, "path", path) | picked
                    })
                    .inner
                }),
                Op::Paint {
                    path,
                    kind,
                    reference,
                    width,
                    height,
                } => {
                    row(ui, "kind", &mut |ui| {
                        ui.horizontal(|ui| {
                            let image = ui.selectable_value(kind, PaintKind::Image, "image").changed();
                            ui.selectable_value(kind, PaintKind::Mask, "mask").changed() | image
                        })
                        .inner
                    });
                    row(ui, "one layer for", &mut |ui| edit_layer_scope(ui, path, &choices.params));
                    row(ui, "layer file", &mut |ui| edit_path(ui, "layer", path));
                    row(ui, "reference", &mut |ui| {
                        let mut node = reference.clone().unwrap_or_default();
                        let changed = edit_node(ui, "reference", &mut node, &choices.images);
                        if changed {
                            *reference = Some(node).filter(|node| !node.is_empty());
                        }
                        changed
                    });
                    let sized = reference.is_none();
                    row(ui, "width", &mut |ui| ui.add_enabled_ui(sized, |ui| edit_size(ui, width)).inner);
                    row(ui, "height", &mut |ui| ui.add_enabled_ui(sized, |ui| edit_size(ui, height)).inner);
                }
                Op::Fill {
                    width,
                    height,
                    index,
                } => {
                    row(ui, "width", &mut |ui| edit_size(ui, width));
                    row(ui, "height", &mut |ui| edit_size(ui, height));
                    row(ui, "index", &mut |ui| edit_index(ui, index, &choices.colors));
                }
                Op::Gradient {
                    width,
                    height,
                    range,
                    from,
                    to,
                    direction,
                } => {
                    row(ui, "width", &mut |ui| edit_size(ui, width));
                    row(ui, "height", &mut |ui| edit_size(ui, height));
                    row(ui, "range", &mut |ui| edit_choice(ui, "range", range, &choices.ranges));
                    row(ui, "from", &mut |ui| edit_fraction(ui, from, 0f32..=1f32));
                    row(ui, "to", &mut |ui| edit_fraction(ui, to, 0f32..=1f32));
                    row(ui, "direction", &mut |ui| edit_direction(ui, direction));
                }
                Op::Remap { input, map } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                    row(ui, "map", &mut |ui| edit_map(ui, map, choices));
                }
                Op::RemapBy { input, by } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                    row(ui, "by", &mut |ui| edit_input(ui, "by", by, &choices.images));
                }
                Op::Darken { input, amount } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                    row(ui, "amount", &mut |ui| edit_amount(ui, amount, 0f32..=1f32, &choices.images));
                }
                Op::Brighten { input, amount } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                    row(ui, "amount", &mut |ui| edit_amount(ui, amount, 0f32..=2f32, &choices.images));
                }
                Op::Contrast {
                    input,
                    amount,
                    pivot,
                } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                    row(ui, "amount", &mut |ui| edit_amount(ui, amount, -1f32..=1f32, &choices.images));
                    row(ui, "pivot", &mut |ui| edit_pivot(ui, pivot));
                }
                Op::Multiply {
                    input,
                    by,
                    strength,
                } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                    row(ui, "by", &mut |ui| edit_input(ui, "by", by, &choices.images));
                    row(ui, "strength", &mut |ui| edit_fraction(ui, strength, 0f32..=1f32));
                }
                Op::Noise { input, amount, seed } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                    row(ui, "amount", &mut |ui| edit_amount(ui, amount, 0f32..=1f32, &choices.images));
                    row(ui, "seed", &mut |ui| ui.add(egui::DragValue::new(seed)).changed());
                }
                Op::Invert { input } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                }
                Op::StepMask { input, lightness } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                    row(ui, "lightness", &mut |ui| edit_fraction(ui, lightness, 0f32..=1f32));
                }
                Op::RangeMask { input, ranges } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                    row(ui, "ranges", &mut |ui| edit_range_set(ui, ranges, &choices.ranges));
                }
                Op::Dither {
                    input,
                    pattern,
                    offset,
                } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                    row(ui, "pattern", &mut |ui| edit_dither_pattern(ui, pattern));
                    row(ui, "offset", &mut |ui| edit_position(ui, offset));
                }
                Op::AlphaMask { input } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                }
                Op::SetAlpha { input, mask } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                    row(ui, "mask", &mut |ui| edit_input(ui, "mask", mask, &choices.masks));
                }
                Op::Not { input } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.masks));
                }
                Op::And { input, with } | Op::Or { input, with } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.masks));
                    row(ui, "with", &mut |ui| edit_input(ui, "with", with, &choices.masks));
                }
                Op::Combine { base, over, mask } => {
                    row(ui, "base", &mut |ui| edit_node(ui, "base", base, &choices.images));
                    row(ui, "over", &mut |ui| edit_input(ui, "over", over, &choices.images));
                    row(ui, "mask", &mut |ui| edit_optional_mask(ui, mask, &choices.masks));
                }
                Op::ScaleInt { input, factor } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                    row(ui, "factor", &mut |ui| {
                        ui.add(egui::DragValue::new(factor).range(1..=16)).changed()
                    });
                }
                Op::Crop {
                    input,
                    x,
                    y,
                    width,
                    height,
                    wrap,
                } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                    row(ui, "x, y", &mut |ui| {
                        ui.horizontal(|ui| {
                            let x = ui.add(egui::DragValue::new(x)).changed();
                            ui.add(egui::DragValue::new(y)).changed() | x
                        })
                        .inner
                    });
                    row(ui, "width", &mut |ui| edit_size(ui, width));
                    row(ui, "height", &mut |ui| edit_size(ui, height));
                    row(ui, "wrap", &mut |ui| {
                        ui.checkbox(wrap, "")
                            .on_hover_text("continue across the edges from the opposite side")
                            .changed()
                    });
                }
                Op::Tile {
                    input,
                    width,
                    height,
                    at,
                } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                    row(ui, "width", &mut |ui| edit_size(ui, width));
                    row(ui, "height", &mut |ui| edit_size(ui, height));
                    row(ui, "at", &mut |ui| edit_position(ui, at));
                }
                Op::Mirror { input, axis } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                    row(ui, "axis", &mut |ui| {
                        ui.horizontal(|ui| {
                            let horizontal = ui
                                .selectable_value(axis, MirrorAxis::Horizontal, "horizontal")
                                .changed();
                            ui.selectable_value(axis, MirrorAxis::Vertical, "vertical").changed()
                                | horizontal
                        })
                        .inner
                    });
                }
                Op::Rotate {
                    input,
                    quarter_turns,
                } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                    row(ui, "quarter turns", &mut |ui| {
                        ui.add(egui::DragValue::new(quarter_turns).range(-3..=3))
                            .on_hover_text("clockwise; negative turns counter-clockwise")
                            .changed()
                    });
                }
            }
        });
    changed
}

/// How an empty choice reads: an input that is not connected
const NOT_CONNECTED: &str = "not connected";

/// A choice among `options`; a value not among them (such as a node that
/// no longer exists) stays selected until replaced
fn edit_choice<T: AsRef<str>>(ui: &mut egui::Ui, id: &str, value: &mut String, options: &[T]) -> bool {
    let get_label = |option: &str| match option.is_empty() {
        true => NOT_CONNECTED.to_string(),
        false => option.to_string(),
    };
    let mut changed = false;
    egui::ComboBox::from_id_salt(id)
        .selected_text(get_label(value))
        .width(160f32)
        .show_ui(ui, |ui| {
            for option in options {
                let option = option.as_ref();
                if ui.selectable_label(value == option, get_label(option)).clicked() && value != option {
                    *value = option.to_string();
                    changed = true;
                }
            }
        });
    changed
}

/// A node to read, or none
fn edit_node(ui: &mut egui::Ui, id: &str, node: &mut String, nodes: &[&str]) -> bool {
    let options: Vec<&str> = std::iter::once("").chain(nodes.iter().copied()).collect();
    edit_choice(ui, id, node, &options)
}

/// A secondary input: node, position and wrapping. Written in the short
/// form while the placement is the default
fn edit_input(ui: &mut egui::Ui, id: &str, input: &mut Input, nodes: &[&str]) -> bool {
    let placement = input.get_placement();
    let mut node = input.get_node().to_string();
    let mut at = (placement.x, placement.y);
    let mut wrap = placement.wrap;
    let mut changed = edit_node(ui, id, &mut node, nodes);
    ui.horizontal(|ui| {
        ui.weak("at");
        changed |= edit_position(ui, &mut at);
        changed |= ui
            .checkbox(&mut wrap, "wrap")
            .on_hover_text("repeat the input over the whole image")
            .changed();
    });
    if changed {
        *input = match (at, wrap) {
            ((0, 0), true) => Input::Name(node),
            _ => Input::Placed { node, at, wrap },
        };
    }
    changed
}

fn edit_optional_mask(ui: &mut egui::Ui, mask: &mut Option<Input>, masks: &[&str]) -> bool {
    let mut enabled = mask.is_some();
    let toggle = ui
        .add_enabled(!masks.is_empty() || enabled, egui::Checkbox::new(&mut enabled, "use a mask"))
        .changed();
    if toggle {
        *mask = match enabled {
            true => masks.first().map(|node| Input::Name(node.to_string())),
            false => None,
        };
    }
    match mask {
        Some(input) => edit_input(ui, "mask", input, masks) | toggle,
        None => toggle,
    }
}

fn edit_position(ui: &mut egui::Ui, at: &mut (i64, i64)) -> bool {
    let x = ui.add(egui::DragValue::new(&mut at.0).prefix("x ")).changed();
    ui.add(egui::DragValue::new(&mut at.1).prefix("y ")).changed() | x
}

/// A constant, or read per pixel from another image's lightness
fn edit_amount(
    ui: &mut egui::Ui,
    amount: &mut Amount,
    range: RangeInclusive<f32>,
    images: &[&str],
) -> bool {
    let mut changed = false;
    let from_image = matches!(amount, Amount::From { .. });
    ui.horizontal(|ui| {
        if ui.selectable_label(!from_image, "constant").clicked() && from_image {
            *amount = Amount::Constant(0.25);
            changed = true;
        }
        let can_read = !images.is_empty();
        if ui
            .add_enabled(can_read, egui::Button::selectable(from_image, "from image"))
            .clicked()
            && !from_image
        {
            *amount = Amount::From {
                from: Input::Name(images[0].to_string()),
                scale: 1f32,
            };
            changed = true;
        }
    });
    changed
        | match amount {
            Amount::Constant(value) => edit_fraction(ui, value, range),
            Amount::From { from, scale } => {
                let input = edit_input(ui, "from", from, images);
                ui.horizontal(|ui| {
                    ui.weak("scale");
                    edit_fraction(ui, scale, 0f32..=2f32)
                })
                .inner
                    | input
            }
        }
}

/// The lightness contrast spreads from: each pixel's range middle, or fixed
fn edit_pivot(ui: &mut egui::Ui, pivot: &mut Option<f32>) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        if ui
            .selectable_label(pivot.is_none(), "range middle")
            .on_hover_text("the middle lightness of each pixel's own range")
            .clicked()
            && pivot.is_some()
        {
            *pivot = None;
            changed = true;
        }
        if ui
            .selectable_label(pivot.is_some(), "fixed")
            .on_hover_text("one lightness for the whole image")
            .clicked()
            && pivot.is_none()
        {
            *pivot = Some(0.5);
            changed = true;
        }
    });
    if let Some(value) = pivot {
        changed |= edit_fraction(ui, value, 0f32..=1f32);
    }
    changed
}

/// A slider; typing a value outside `range` is allowed
fn edit_fraction(ui: &mut egui::Ui, value: &mut f32, range: RangeInclusive<f32>) -> bool {
    ui.add(
        egui::Slider::new(value, range)
            .clamping(SliderClamping::Never)
            .step_by(0.01)
            .fixed_decimals(2),
    )
    .changed()
}

fn edit_size(ui: &mut egui::Ui, value: &mut usize) -> bool {
    ui.add(egui::DragValue::new(value).range(1..=4096)).changed()
}

fn edit_direction(ui: &mut egui::Ui, direction: &mut Direction) -> bool {
    ui.horizontal(|ui| {
        let horizontal = ui
            .selectable_value(direction, Direction::Horizontal, "horizontal")
            .changed();
        ui.selectable_value(direction, Direction::Vertical, "vertical").changed() | horizontal
    })
    .inner
}

fn edit_dither_pattern(ui: &mut egui::Ui, pattern: &mut DitherPattern) -> bool {
    ui.horizontal(|ui| {
        let small = ui
            .selectable_value(pattern, DitherPattern::Bayer4, "4×4")
            .on_hover_text("17 levels; tiles on sizes divisible by 4")
            .changed();
        ui.selectable_value(pattern, DitherPattern::Bayer8, "8×8")
            .on_hover_text("65 levels; tiles on sizes divisible by 8")
            .changed()
            | small
    })
    .inner
}

/// Ranges as checkboxes, kept in palette order
fn edit_range_set(ui: &mut egui::Ui, selected: &mut Vec<String>, ranges: &[String]) -> bool {
    let mut changed = false;
    for range in ranges {
        let mut checked = selected.contains(range);
        if ui.checkbox(&mut checked, range).changed() {
            changed = true;
        }
        match checked {
            true if !selected.contains(range) => selected.push(range.clone()),
            false => selected.retain(|other| other != range),
            true => (),
        }
    }
    if changed {
        selected.sort_by_key(|name| ranges.iter().position(|range| range == name));
    }
    changed
}

/// An index, with the palette to pick from
fn edit_index(ui: &mut egui::Ui, index: &mut u32, colors: &[[u8; 4]]) -> bool {
    let last = colors.len().saturating_sub(1) as u32;
    let mut changed = false;
    ui.horizontal(|ui| {
        changed |= ui.add(egui::DragValue::new(index).range(0..=last)).changed();
        if let Some([red, green, blue, _]) = colors.get(*index as usize) {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(18f32), Sense::hover());
            ui.painter().rect_filled(rect, 2f32, Color32::from_rgb(*red, *green, *blue));
        }
    });
    ui.collapsing("palette", |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        for (row, chunk) in colors.chunks(16).enumerate() {
            ui.horizontal(|ui| {
                for (column, [red, green, blue, _]) in chunk.iter().enumerate() {
                    let position = (row * 16 + column) as u32;
                    let (rect, response) = ui.allocate_exact_size(Vec2::splat(12f32), Sense::click());
                    ui.painter().rect_filled(rect, 0f32, Color32::from_rgb(*red, *green, *blue));
                    if position == *index {
                        ui.painter().rect_stroke(
                            rect,
                            0f32,
                            egui::Stroke::new(2f32, Color32::WHITE),
                            egui::StrokeKind::Inside,
                        );
                    }
                    if response.on_hover_text(format!("{position}")).clicked() && position != *index {
                        *index = position;
                        changed = true;
                    }
                }
            });
        }
    });
    changed
}

/// Range pairs written in the node, or a .map file, with conversion
/// between the two
fn edit_map(ui: &mut egui::Ui, map: &mut MapSource, choices: &Choices) -> bool {
    let mut changed = false;
    let in_node = matches!(map, MapSource::Pairs(_));
    ui.horizontal(|ui| {
        if ui.selectable_label(in_node, "in the node").clicked() && !in_node {
            // Start from the file's pairs when it can be read
            let pairs = match map {
                MapSource::File(path) => PaletteMapping::read_pairs(&choices.base_dir.join(&*path)).unwrap_or_default(),
                MapSource::Pairs(_) => vec![],
            };
            *map = MapSource::Pairs(pairs);
            changed = true;
        }
        if ui.selectable_label(!in_node, "from a file").clicked() && in_node {
            *map = MapSource::File(String::new());
            changed = true;
        }
    });
    // Set when the pairs were saved to a file the node should use
    let mut saved_file = None;
    match map {
        MapSource::Pairs(pairs) => {
            let mut removed = None;
            egui::Grid::new("pairs").num_columns(4).show(ui, |ui| {
                for (row, (source, target)) in pairs.iter_mut().enumerate() {
                    changed |= edit_choice(ui, &format!("map source {row}"), source, &choices.ranges);
                    ui.label("→");
                    changed |= edit_choice(ui, &format!("map target {row}"), target, &choices.ranges);
                    if ui.small_button("✕").on_hover_text("remove").clicked() {
                        removed = Some(row);
                    }
                    ui.end_row();
                }
            });
            if let Some(row) = removed {
                pairs.remove(row);
                changed = true;
            }
            ui.horizontal(|ui| {
                if ui.button("Add").on_hover_text("map another range").clicked() {
                    // The first range not mapped yet, kept as it is
                    let range = choices
                        .ranges
                        .iter()
                        .find(|range| !pairs.iter().any(|(source, _)| source == *range))
                        .or(choices.ranges.first())
                        .cloned()
                        .unwrap_or_default();
                    pairs.push((range.clone(), range));
                    changed = true;
                }
                if ui
                    .add_enabled(!pairs.is_empty(), egui::Button::new("Save as file…"))
                    .on_hover_text("write the pairs to a .map file and use that file, to share it")
                    .clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .set_directory(choices.base_dir)
                        .add_filter("range map", &["map"])
                        .save_file()
                {
                    match std::fs::write(&path, create_map_text(pairs)) {
                        Ok(()) => saved_file = Some(get_relative_path(&path, choices.base_dir)),
                        Err(error) => {
                            ui.colored_label(egui::Color32::from_rgb(230, 90, 90), format!("cannot write: {error}"));
                        }
                    }
                }
            });
        }
        MapSource::File(path) => {
            ui.horizontal(|ui| {
                if ui.button("File…").clicked()
                    && let Some(picked) = rfd::FileDialog::new()
                        .set_directory(choices.base_dir)
                        .add_filter("range map", &["map"])
                        .pick_file()
                {
                    *path = get_relative_path(&picked, choices.base_dir);
                    changed = true;
                }
                changed |= edit_path(ui, "map", path);
            });
        }
    }
    if let Some(path) = saved_file {
        *map = MapSource::File(path);
        changed = true;
    }
    changed
}

/// Whether a layer path names one layer for the pipeline or one per value
/// of a parameter, through `_{param_stem}` before the extension
fn edit_layer_scope(ui: &mut egui::Ui, path: &mut String, params: &[String]) -> bool {
    let current = params.iter().find(|param| path.contains(&format!("{{{param}_stem}}")));
    let label = |param: Option<&String>| match param {
        Some(param) => format!("each {param}"),
        None => "the pipeline".to_string(),
    };
    let mut chosen = current.cloned();
    egui::ComboBox::from_id_salt("layer scope")
        .selected_text(label(current))
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut chosen, None, label(None));
            for param in params {
                ui.selectable_value(&mut chosen, Some(param.clone()), label(Some(param)));
            }
        })
        .response
        .on_hover_text("per texture layers are named after the parameter's file");
    if chosen.as_ref() == current {
        return false;
    }
    *path = create_layer_path(path, params, chosen.as_deref());
    true
}

/// `path` without any `_{param_stem}`, then with the chosen one before the
/// extension
pub fn create_layer_path(path: &str, params: &[String], param: Option<&str>) -> String {
    let mut stripped = path.to_string();
    for other in params {
        stripped = stripped.replace(&format!("_{{{other}_stem}}"), "");
        stripped = stripped.replace(&format!("{{{other}_stem}}"), "");
    }
    let Some(param) = param else {
        return stripped;
    };
    let (stem, extension) = match stripped.rsplit_once('.') {
        Some((stem, extension)) if !extension.contains('/') => (stem.to_string(), format!(".{extension}")),
        _ => (stripped.clone(), String::new()),
    };
    format!("{stem}_{{{param}_stem}}{extension}")
}

/// `path` relative to `base_dir` when inside it, absolute otherwise
pub fn get_relative_path(path: &Path, base_dir: &Path) -> String {
    path.strip_prefix(base_dir)
        .unwrap_or(path)
        .display()
        .to_string()
}

/// A .map file listing `pairs`
fn create_map_text(pairs: &[(String, String)]) -> String {
    let lines: String = pairs
        .iter()
        .map(|(source, target)| format!("    ({source:?}, {target:?}),\n"))
        .collect();
    format!("[\n{lines}]\n")
}

/// A path, applied when editing ends so half-typed paths are not loaded
pub fn edit_path(ui: &mut egui::Ui, id: &str, value: &mut String) -> bool {
    let buffer_id = ui.scope_id().with(("path buffer", id));
    let mut buffer = ui
        .data(|data| data.get_temp::<String>(buffer_id))
        .unwrap_or_else(|| value.clone());
    let response = ui.add(egui::TextEdit::singleline(&mut buffer).desired_width(200f32));
    let finished = response.lost_focus();
    match response.has_focus() {
        true => {
            ui.data_mut(|data| data.insert_temp(buffer_id, buffer.clone()));
        }
        false => ui.data_mut(|data| data.remove::<String>(buffer_id)),
    }
    if finished && buffer != *value {
        *value = buffer;
        return true;
    }
    false
}
