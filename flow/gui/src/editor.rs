//! Forms for editing a node's settings; every function returns whether the
//! value changed

use std::ops::RangeInclusive;
use std::path::Path;

use eframe::egui::{self, Color32, Sense, SliderClamping, Vec2};
use palettecore::color_palette::{PaletteMapping, ScaleFactor};
use pal_flow::pipeline::{
    Amount, Direction, DitherPattern, Falloff, Input, Kind, MapSource, MathOp, MirrorAxis, Num, NumberValue, Op,
    PaintKind, PathPartKind, RoundMode, SizeAxis, Txt,
};

/// What the forms offer as choices
pub struct Choices<'a> {
    /// Nodes producing images, other than the edited node
    pub images: Vec<&'a str>,
    /// Nodes producing masks, other than the edited node
    pub masks: Vec<&'a str>,
    /// Nodes producing numbers, other than the edited node
    pub numbers: Vec<&'a str>,
    /// Nodes producing text, other than the edited node
    pub texts: Vec<&'a str>,
    /// Range names of the palette
    pub ranges: Vec<String>,
    /// Palette colors by index
    pub colors: Vec<[u8; 4]>,
    /// Directory of the pipeline file, which paths are relative to
    pub base_dir: &'a Path,
    /// Declared parameters
    pub params: Vec<String>,
}

impl Choices<'_> {
    /// The nodes producing `kind`
    fn get_nodes(&self, kind: Kind) -> &[&str] {
        match kind {
            Kind::Image => &self.images,
            Kind::Mask => &self.masks,
            Kind::Number => &self.numbers,
            Kind::Text => &self.texts,
        }
    }
}

pub fn edit_op(ui: &mut egui::Ui, op: &mut Op, choices: &Choices) -> bool {
    edit_op_rows(ui, op, choices, None).0
}

/// The form, or only its row labelled `only`; returns whether the value
/// changed and how many rows were shown
pub fn edit_op_rows(ui: &mut egui::Ui, op: &mut Op, choices: &Choices, only: Option<&str>) -> (bool, usize) {
    let mut changed = false;
    let mut shown = 0;
    egui::Grid::new("op")
        .num_columns(2)
        .spacing([8f32, 6f32])
        .show(ui, |ui| {
            let mut row = |ui: &mut egui::Ui, label: &str, edit: &mut dyn FnMut(&mut egui::Ui) -> bool| {
                if only.is_some_and(|only| only != label) {
                    return;
                }
                shown += 1;
                ui.label(label);
                ui.vertical(|ui| changed |= edit(ui));
                ui.end_row();
            };
            match op {
                Op::Input { kind } => row(ui, "kind", &mut |ui| edit_kind(ui, kind)),
                // Its settings have a section of their own; number inputs
                // take values here
                Op::Group { path, inputs, shape, .. } => {
                    row(ui, "group file", &mut |ui| edit_path(ui, "group", path));
                    let numbers: Vec<String> = shape
                        .0
                        .iter()
                        .flat_map(|shape| shape.inputs.iter())
                        .filter(|(_, kind)| *kind == Kind::Number)
                        .map(|(name, _)| name.clone())
                        .collect();
                    for name in numbers {
                        row(ui, &name, &mut |ui| {
                            let mut value = inputs.get(&name).cloned().unwrap_or(Num::Value(0f64));
                            let changed = edit_number(ui, &name, &mut value, &choices.numbers);
                            if changed {
                                inputs.insert(name.clone(), value);
                            }
                            changed
                        });
                    }
                }
                Op::Load { path } => row(ui, "path", &mut |ui| {
                    edit_txt(ui, "path", path, |ui, path| {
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
                    // A path from a text node is built there, not here
                    let written = path.get_node().is_none();
                    row(ui, "one layer for", &mut |ui| {
                        ui.add_enabled_ui(written, |ui| edit_layer_scope(ui, path.get_template_mut(), &choices.params)).inner
                    });
                    row(ui, "layer file", &mut |ui| edit_txt(ui, "layer", path, |ui, path| edit_path(ui, "layer", path)));
                    row(ui, "reference", &mut |ui| {
                        let mut node = reference.clone().unwrap_or_default();
                        let changed = edit_node(ui, "reference", &mut node, &choices.images);
                        if changed {
                            *reference = Some(node).filter(|node| !node.is_empty());
                        }
                        changed
                    });
                    let sized = reference.is_none();
                    row(ui, "width", &mut |ui| ui.add_enabled_ui(sized, |ui| edit_size(ui, "width", width, &choices.numbers)).inner);
                    row(ui, "height", &mut |ui| ui.add_enabled_ui(sized, |ui| edit_size(ui, "height", height, &choices.numbers)).inner);
                }
                Op::Fill {
                    width,
                    height,
                    index,
                } => {
                    row(ui, "width", &mut |ui| edit_size(ui, "width", width, &choices.numbers));
                    row(ui, "height", &mut |ui| edit_size(ui, "height", height, &choices.numbers));
                    row(ui, "transparent", &mut |ui| {
                        let mut transparent = index.is_none();
                        let changed = ui.checkbox(&mut transparent, "").changed();
                        if changed {
                            *index = (!transparent).then_some(Num::Value(0));
                        }
                        changed
                    });
                    if let Some(index) = index {
                        row(ui, "index", &mut |ui| {
                            edit_num(ui, "index", index, &choices.numbers, 0, |ui, index| edit_index(ui, index, &choices.colors))
                        });
                    }
                }
                Op::Gradient {
                    width,
                    height,
                    range,
                    from,
                    to,
                    direction,
                    falloff,
                } => {
                    row(ui, "width", &mut |ui| edit_size(ui, "width", width, &choices.numbers));
                    row(ui, "height", &mut |ui| edit_size(ui, "height", height, &choices.numbers));
                    row(ui, "range", &mut |ui| edit_choice(ui, "range", range, &choices.ranges));
                    row(ui, "from", &mut |ui| edit_fraction(ui, "from", from, 0f32..=1f32, &choices.numbers));
                    row(ui, "to", &mut |ui| edit_fraction(ui, "to", to, 0f32..=1f32, &choices.numbers));
                    row(ui, "direction", &mut |ui| edit_direction(ui, direction));
                    row(ui, "falloff", &mut |ui| edit_falloff(ui, falloff));
                }
                Op::Remap { input, map } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                    row(ui, "map", &mut |ui| edit_map(ui, map, choices));
                }
                Op::RemapBy { input, by } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                    row(ui, "by", &mut |ui| edit_input(ui, "by", by, &choices.images, &choices.numbers));
                }
                Op::Darken { input, amount } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                    row(ui, "amount", &mut |ui| edit_amount(ui, amount, 0f32..=1f32, choices));
                }
                Op::Brighten { input, amount } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                    row(ui, "amount", &mut |ui| edit_amount(ui, amount, 0f32..=2f32, choices));
                }
                Op::Contrast {
                    input,
                    amount,
                    pivot,
                } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                    row(ui, "amount", &mut |ui| edit_amount(ui, amount, -1f32..=1f32, choices));
                    row(ui, "pivot", &mut |ui| edit_pivot(ui, pivot, &choices.numbers));
                }
                Op::Multiply {
                    input,
                    by,
                    strength,
                } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                    row(ui, "by", &mut |ui| edit_input(ui, "by", by, &choices.images, &choices.numbers));
                    row(ui, "strength", &mut |ui| edit_fraction(ui, "strength", strength, 0f32..=1f32, &choices.numbers));
                }
                Op::Noise { input, amount, seed } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                    row(ui, "amount", &mut |ui| edit_amount(ui, amount, 0f32..=1f32, choices));
                    row(ui, "seed", &mut |ui| {
                        edit_num(ui, "seed", seed, &choices.numbers, 0, |ui, seed| ui.add(egui::DragValue::new(seed)).changed())
                    });
                }
                Op::Invert { input } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                }
                Op::StepMask { input, lightness } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                    row(ui, "lightness", &mut |ui| edit_fraction(ui, "lightness", lightness, 0f32..=1f32, &choices.numbers));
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
                    row(ui, "offset", &mut |ui| edit_position(ui, offset, &choices.numbers));
                }
                Op::AlphaMask { input } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                }
                Op::SetAlpha { input, mask } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                    row(ui, "mask", &mut |ui| edit_input(ui, "mask", mask, &choices.masks, &choices.numbers));
                }
                Op::Not { input } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.masks));
                }
                Op::And { input, with } | Op::Or { input, with } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.masks));
                    row(ui, "with", &mut |ui| edit_input(ui, "with", with, &choices.masks, &choices.numbers));
                }
                Op::Combine { base, over, mask } => {
                    row(ui, "base", &mut |ui| edit_node(ui, "base", base, &choices.images));
                    row(ui, "over", &mut |ui| edit_input(ui, "over", over, &choices.images, &choices.numbers));
                    row(ui, "mask", &mut |ui| edit_optional_mask(ui, mask, &choices.masks, &choices.numbers));
                }
                Op::Scale { input, x, y } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                    row(ui, "x", &mut |ui| {
                        edit_num(ui, "x", x, &choices.numbers, ScaleFactor::default(), |ui, x| edit_scale_factor(ui, "x", x))
                    });
                    let mut y_factor = y.clone().unwrap_or_else(|| x.clone());
                    row(ui, "y", &mut |ui| {
                        let changed = edit_num(ui, "y", &mut y_factor, &choices.numbers, ScaleFactor::default(), |ui, y| {
                            edit_scale_factor(ui, "y", y)
                        });
                        if changed {
                            *y = Some(y_factor.clone());
                        }
                        changed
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
                    row(ui, "x", &mut |ui| edit_whole(ui, "x", x, &choices.numbers));
                    row(ui, "y", &mut |ui| edit_whole(ui, "y", y, &choices.numbers));
                    row(ui, "width", &mut |ui| edit_size(ui, "width", width, &choices.numbers));
                    row(ui, "height", &mut |ui| edit_size(ui, "height", height, &choices.numbers));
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
                    row(ui, "width", &mut |ui| edit_size(ui, "width", width, &choices.numbers));
                    row(ui, "height", &mut |ui| edit_size(ui, "height", height, &choices.numbers));
                    row(ui, "at", &mut |ui| edit_position(ui, at, &choices.numbers));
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
                    row(ui, "quarter_turns", &mut |ui| {
                        edit_num(ui, "quarter_turns", quarter_turns, &choices.numbers, 1, |ui, turns| {
                            ui.add(egui::DragValue::new(turns).range(-3..=3))
                                .on_hover_text("clockwise; negative turns counter-clockwise")
                                .changed()
                        })
                    });
                }
                Op::Number { value } => {
                    row(ui, "value", &mut |ui| ui.add(egui::DragValue::new(value).speed(0.1)).changed());
                }
                Op::Math { op, a, b } => {
                    row(ui, "op", &mut |ui| {
                        let mut changed = false;
                        egui::ComboBox::from_id_salt("math op").selected_text(op.get_name()).show_ui(ui, |ui| {
                            for option in MathOp::ALL {
                                changed |= ui.selectable_value(op, option, option.get_name()).changed();
                            }
                        });
                        changed
                    });
                    row(ui, "a", &mut |ui| edit_number(ui, "a", a, &choices.numbers));
                    row(ui, "b", &mut |ui| edit_number(ui, "b", b, &choices.numbers));
                }
                Op::Round { input, mode } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.numbers));
                    row(ui, "mode", &mut |ui| {
                        ui.horizontal(|ui| {
                            let nearest = ui.selectable_value(mode, RoundMode::Nearest, "nearest").changed();
                            let down = ui.selectable_value(mode, RoundMode::Down, "down").changed();
                            ui.selectable_value(mode, RoundMode::Up, "up").changed() | nearest | down
                        })
                        .inner
                    });
                }
                Op::Size { input, axis } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.images));
                    row(ui, "axis", &mut |ui| {
                        ui.horizontal(|ui| {
                            let width = ui.selectable_value(axis, SizeAxis::Width, "width").changed();
                            ui.selectable_value(axis, SizeAxis::Height, "height").changed() | width
                        })
                        .inner
                    });
                }
                Op::Fallback { kind, input, otherwise } => {
                    row(ui, "kind", &mut |ui| {
                        let changed = edit_kind(ui, kind);
                        // Nodes of the old kind no longer fit
                        if changed {
                            input.clear();
                            otherwise.clear();
                        }
                        changed
                    });
                    let nodes = choices.get_nodes(*kind);
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, nodes));
                    row(ui, "otherwise", &mut |ui| {
                        let changed = edit_node(ui, "otherwise", otherwise, nodes);
                        ui.weak("used where a file the input needs is missing");
                        changed
                    });
                }
                Op::Text { value } => row(ui, "text", &mut |ui| {
                    let changed = edit_path(ui, "text", value);
                    ui.weak("{name} is the value of parameter name");
                    changed
                }),
                Op::Join { first, second } => {
                    row(ui, "first", &mut |ui| edit_txt(ui, "first", first, |ui, text| edit_path(ui, "first", text)));
                    row(ui, "second", &mut |ui| edit_txt(ui, "second", second, |ui, text| edit_path(ui, "second", text)));
                }
                Op::PathPart { input, part } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.texts));
                    row(ui, "part", &mut |ui| {
                        ui.horizontal(|ui| {
                            let mut changed = false;
                            for option in PathPartKind::ALL {
                                changed |= ui.selectable_value(part, option, option.get_name()).changed();
                            }
                            changed
                        })
                        .inner
                    });
                }
                Op::Slice { input, start, end } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.texts));
                    row(ui, "start", &mut |ui| {
                        let changed = edit_whole(ui, "start", start, &choices.numbers);
                        ui.weak("characters; negative counts from the end");
                        changed
                    });
                    row(ui, "end", &mut |ui| {
                        let mut to_end = end.is_none();
                        let toggled = ui.checkbox(&mut to_end, "to the end").changed();
                        if toggled {
                            *end = (!to_end).then_some(Num::Value(-1));
                        }
                        match end {
                            Some(end) => edit_whole(ui, "end", end, &choices.numbers) | toggled,
                            None => toggled,
                        }
                    });
                }
                Op::Split { input, separator, index } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.texts));
                    row(ui, "separator", &mut |ui| {
                        edit_txt(ui, "separator", separator, |ui, text| edit_path(ui, "separator", text))
                    });
                    row(ui, "index", &mut |ui| {
                        let changed = edit_whole(ui, "index", index, &choices.numbers);
                        ui.weak("0 is the first piece, -1 the last");
                        changed
                    });
                }
                Op::Replace { input, from, to } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.texts));
                    row(ui, "from", &mut |ui| edit_txt(ui, "from", from, |ui, text| edit_path(ui, "from", text)));
                    row(ui, "to", &mut |ui| edit_txt(ui, "to", to, |ui, text| edit_path(ui, "to", text)));
                }
                Op::Format { input, digits } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.numbers));
                    row(ui, "digits", &mut |ui| {
                        let changed = edit_num(ui, "digits", digits, &choices.numbers, 0, |ui, digits| {
                            ui.add(egui::DragValue::new(digits).range(0..=64)).changed()
                        });
                        ui.weak("zeros in front up to this many digits; rounded to a whole number");
                        changed
                    });
                }
                Op::Parse { input } => {
                    row(ui, "input", &mut |ui| edit_node(ui, "input", input, &choices.texts));
                }
            }
        });
    (changed, shown)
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
fn edit_input(ui: &mut egui::Ui, id: &str, input: &mut Input, nodes: &[&str], numbers: &[&str]) -> bool {
    let mut node = input.get_node().to_string();
    let (mut at, mut wrap) = match input {
        Input::Placed { at, wrap, .. } => (at.clone(), *wrap),
        Input::Name(_) => (Default::default(), true),
    };
    let mut changed = edit_node(ui, id, &mut node, nodes);
    ui.horizontal(|ui| {
        ui.weak("at");
        ui.push_id(id, |ui| changed |= edit_position(ui, &mut at, numbers));
        changed |= ui
            .checkbox(&mut wrap, "wrap")
            .on_hover_text("repeat the input over the whole image")
            .changed();
    });
    if changed {
        let unplaced = at == Default::default() && wrap;
        *input = match unplaced {
            true => Input::Name(node),
            false => Input::Placed { node, at, wrap },
        };
    }
    changed
}

fn edit_optional_mask(ui: &mut egui::Ui, mask: &mut Option<Input>, masks: &[&str], numbers: &[&str]) -> bool {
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
        Some(input) => edit_input(ui, "mask", input, masks, numbers) | toggle,
        None => toggle,
    }
}

fn edit_position(ui: &mut egui::Ui, at: &mut (Num<i64>, Num<i64>), numbers: &[&str]) -> bool {
    let x = edit_num(ui, "x", &mut at.0, numbers, 0, |ui, x| ui.add(egui::DragValue::new(x).prefix("x ")).changed());
    edit_num(ui, "y", &mut at.1, numbers, 0, |ui, y| ui.add(egui::DragValue::new(y).prefix("y ")).changed()) | x
}

/// A setting's value, edited by `edit_value`; while a number node is
/// connected to its port, the node instead, with × to disconnect it and
/// return to the value
fn edit_num<T: NumberValue>(
    ui: &mut egui::Ui,
    id: &str,
    num: &mut Num<T>,
    _numbers: &[&str],
    _default: T,
    edit_value: impl FnOnce(&mut egui::Ui, &mut T) -> bool,
) -> bool {
    ui.push_id(id, |ui| {
        ui.horizontal(|ui| match num {
            Num::Value(value) => edit_value(ui, value),
            Num::Node(node) | Num::Linked { node, .. } => {
                ui.label(format!("← {node}"));
                let disconnect = ui
                    .small_button("×")
                    .on_hover_text("disconnect the number node and use the value again")
                    .clicked();
                if disconnect {
                    *num = Num::Value(num.get());
                }
                disconnect
            }
        })
        .inner
    })
    .inner
}

/// A text setting's template, edited by `edit_template`; while a text node
/// is connected to its port, the node instead, with × to disconnect it and
/// return to the template
fn edit_txt(ui: &mut egui::Ui, id: &str, text: &mut Txt, edit_template: impl FnOnce(&mut egui::Ui, &mut String) -> bool) -> bool {
    ui.push_id(id, |ui| {
        ui.horizontal(|ui| match text.get_node() {
            None => edit_template(ui, text.get_template_mut()),
            Some(node) => {
                ui.label(format!("← {node}"));
                let disconnect = ui
                    .small_button("×")
                    .on_hover_text("disconnect the text node and use the written text again")
                    .clicked();
                if disconnect {
                    text.clear();
                }
                disconnect
            }
        })
        .inner
    })
    .inner
}

/// What a node gives: an image, a mask, a number or a text
fn edit_kind(ui: &mut egui::Ui, kind: &mut Kind) -> bool {
    ui.horizontal(|ui| {
        let mut changed = false;
        for (option, label) in [
            (Kind::Image, "image"),
            (Kind::Mask, "mask"),
            (Kind::Number, "number"),
            (Kind::Text, "text"),
        ] {
            changed |= ui.selectable_value(kind, option, label).changed();
        }
        changed
    })
    .inner
}

/// A plain number, or a number node
fn edit_number(ui: &mut egui::Ui, id: &str, number: &mut Num<f64>, numbers: &[&str]) -> bool {
    edit_num(ui, id, number, numbers, 0f64, |ui, value| ui.add(egui::DragValue::new(value).speed(0.1)).changed())
}

/// A whole number, possibly negative
fn edit_whole(ui: &mut egui::Ui, id: &str, number: &mut Num<i64>, numbers: &[&str]) -> bool {
    edit_num(ui, id, number, numbers, 0, |ui, value| ui.add(egui::DragValue::new(value)).changed())
}

/// A constant, a number node, or read per pixel from another image's
/// lightness
fn edit_amount(ui: &mut egui::Ui, amount: &mut Amount, range: RangeInclusive<f32>, choices: &Choices) -> bool {
    let images = &choices.images;
    let mut changed = false;
    let from_image = matches!(amount, Amount::From { .. });
    ui.horizontal(|ui| {
        if ui.selectable_label(!from_image, "constant").clicked() && from_image {
            *amount = Amount::Constant(Num::Value(0.25));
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
                scale: Num::Value(1f32),
            };
            changed = true;
        }
    });
    changed
        | match amount {
            Amount::Constant(value) => edit_fraction(ui, "amount", value, range, &choices.numbers),
            Amount::From { from, scale } => {
                let input = edit_input(ui, "from", from, images, &choices.numbers);
                ui.horizontal(|ui| {
                    ui.weak("scale");
                    edit_fraction(ui, "scale", scale, 0f32..=2f32, &choices.numbers)
                })
                .inner
                    | input
            }
        }
}

/// The lightness contrast spreads from: each pixel's range middle, or fixed
fn edit_pivot(ui: &mut egui::Ui, pivot: &mut Option<Num<f32>>, numbers: &[&str]) -> bool {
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
            *pivot = Some(Num::Value(0.5));
            changed = true;
        }
    });
    if let Some(value) = pivot {
        changed |= edit_fraction(ui, "pivot", value, 0f32..=1f32, numbers);
    }
    changed
}

/// A slider, or a number node; typing a value outside `range` is allowed
fn edit_fraction(ui: &mut egui::Ui, id: &str, value: &mut Num<f32>, range: RangeInclusive<f32>, numbers: &[&str]) -> bool {
    edit_num(ui, id, value, numbers, *range.start(), |ui, value| {
        ui.add(
            egui::Slider::new(value, range)
                .clamping(SliderClamping::Never)
                .step_by(0.01)
                .fixed_decimals(2),
        )
        .changed()
    })
}

/// A size in pixels, or a number node
fn edit_size(ui: &mut egui::Ui, id: &str, value: &mut Num<usize>, numbers: &[&str]) -> bool {
    edit_num(ui, id, value, numbers, 64, |ui, value| ui.add(egui::DragValue::new(value).range(1..=4096)).changed())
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

fn edit_falloff(ui: &mut egui::Ui, falloff: &mut Falloff) -> bool {
    ui.horizontal(|ui| {
        let linear = ui.selectable_value(falloff, Falloff::Linear, "linear").changed();
        let circle = ui
            .selectable_value(falloff, Falloff::Circle, "circle")
            .on_hover_text("a quarter circle, steep at from and flat at to")
            .changed();
        let reversed = ui
            .selectable_value(falloff, Falloff::CircleReversed, "circle reversed")
            .on_hover_text("a quarter circle, flat at from and steep at to")
            .changed();
        linear | circle | reversed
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

/// A scale factor typed as 2, 2/3 or 0.75, applied when editing ends;
/// text that is no factor is shown in red and not applied
fn edit_scale_factor(ui: &mut egui::Ui, id: &str, value: &mut ScaleFactor) -> bool {
    let buffer_id = ui.scope_id().with(("factor buffer", id));
    let mut buffer = ui
        .data(|data| data.get_temp::<String>(buffer_id))
        .unwrap_or_else(|| value.to_string());
    let parsed = buffer.parse::<ScaleFactor>();
    let mut text = egui::TextEdit::singleline(&mut buffer).desired_width(60f32);
    if parsed.is_err() {
        text = text.text_color(Color32::from_rgb(230, 90, 90));
    }
    let response = ui.add(text);
    let response = match &parsed {
        Err(problem) => response.on_hover_text(problem),
        Ok(_) => response.on_hover_text("2 doubles, 1/2 or 0.5 halves; output sizes round up"),
    };
    let finished = response.lost_focus();
    match response.has_focus() {
        true => {
            ui.data_mut(|data| data.insert_temp(buffer_id, buffer.clone()));
        }
        false => ui.data_mut(|data| data.remove::<String>(buffer_id)),
    }
    if finished && let Ok(factor) = buffer.parse::<ScaleFactor>() && factor != *value {
        *value = factor;
        return true;
    }
    false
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
