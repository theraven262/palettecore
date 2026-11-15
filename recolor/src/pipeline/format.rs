//! Pipeline file format; see pipelines/README.md for the reference

use std::fmt;

use dpal::color_palette::{Axis, ImageFormat, Placement};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Pipeline {
    pub palette: PaletteSource,
    /// Declared parameters with their saved values, relative to the
    /// pipeline file like other paths; an empty value is no value
    #[serde(
        default,
        deserialize_with = "read_params",
        serialize_with = "write_params",
        skip_serializing_if = "IndexMap::is_empty"
    )]
    pub params: IndexMap<String, String>,
    /// In file order
    pub nodes: IndexMap<String, Op>,
    pub outputs: IndexMap<String, Output>,
    /// Node positions in editors; not used for evaluation
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub layout: IndexMap<String, (i32, i32)>,
}

/// Parameters as written: names only, or names with values
#[derive(Deserialize)]
#[serde(untagged)]
enum StoredParams {
    Names(Vec<String>),
    Values(IndexMap<String, String>),
}

fn read_params<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<IndexMap<String, String>, D::Error> {
    Ok(match StoredParams::deserialize(deserializer)? {
        StoredParams::Names(names) => names.into_iter().map(|name| (name, String::new())).collect(),
        StoredParams::Values(values) => values,
    })
}

/// Names only while no parameter has a value
fn write_params<S: serde::Serializer>(params: &IndexMap<String, String>, serializer: S) -> Result<S::Ok, S::Error> {
    match params.values().all(String::is_empty) {
        true => serializer.collect_seq(params.keys()),
        false => params.serialize(serializer),
    }
}

impl Pipeline {
    /// Saved parameter values, without the empty ones
    pub fn get_param_values(&self) -> std::collections::HashMap<String, String> {
        self.params
            .iter()
            .filter(|(_, value)| !value.is_empty())
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct PaletteSource {
    pub image: String,
    pub ranges: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Output {
    Path(String),
    Detailed {
        path: String,
        #[serde(default, skip_serializing_if = "is_default")]
        format: OutputFormat,
    },
}

impl Output {
    pub fn get_path(&self) -> &str {
        match self {
            Output::Path(path) | Output::Detailed { path, .. } => path,
        }
    }
    pub fn get_format(&self) -> ImageFormat {
        match self {
            Output::Path(_) => ImageFormat::Auto,
            Output::Detailed { format, .. } => match format {
                OutputFormat::Auto => ImageFormat::Auto,
                OutputFormat::Indexed => ImageFormat::Indexed,
                OutputFormat::Rgba => ImageFormat::Rgba,
            },
        }
    }
}

#[derive(Debug, Deserialize, Serialize, Default, Clone, Copy, PartialEq)]
pub enum OutputFormat {
    #[default]
    Auto,
    Indexed,
    Rgba,
}

/// A secondary input: a node name, or a node placed on the primary input
#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
#[serde(untagged)]
pub enum Input {
    Name(String),
    Placed {
        node: String,
        #[serde(default, skip_serializing_if = "is_default")]
        at: (i64, i64),
        #[serde(default = "get_true", skip_serializing_if = "is_true")]
        wrap: bool,
    },
}

fn get_true() -> bool {
    true
}

fn is_true(value: &bool) -> bool {
    *value
}

fn get_one() -> f32 {
    1f32
}

fn is_one(value: &f32) -> bool {
    *value == 1f32
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

impl Input {
    pub fn get_node(&self) -> &str {
        match self {
            Input::Name(node) | Input::Placed { node, .. } => node,
        }
    }
    pub fn get_placement(&self) -> Placement {
        match self {
            Input::Name(_) => Placement::default(),
            Input::Placed { at, wrap, .. } => Placement {
                x: at.0,
                y: at.1,
                wrap: *wrap,
            },
        }
    }
}

/// What a Paint node paints
#[derive(Debug, Deserialize, Serialize, Default, Clone, Copy, PartialEq)]
pub enum PaintKind {
    /// Palette indices; unpainted pixels are transparent, so they have no
    /// effect where the image is a secondary input
    #[default]
    Image,
    /// Set where painted
    Mask,
}

/// Threshold pattern of a Dither: an ordered (Bayer) matrix, fixed to
/// pixel positions so the result repeats exactly and tiles when the size
/// divides the image's
#[derive(Debug, Deserialize, Serialize, Default, Clone, Copy, PartialEq)]
pub enum DitherPattern {
    /// 4×4: 17 levels
    #[default]
    Bayer4,
    /// 8×8: 65 levels
    Bayer8,
}

impl DitherPattern {
    pub fn get_size(&self) -> usize {
        match self {
            DitherPattern::Bayer4 => 4,
            DitherPattern::Bayer8 => 8,
        }
    }
}

/// Range pairs of a Remap: written in the node, or the path of a .map file
#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
#[serde(untagged)]
pub enum MapSource {
    /// (source range, target range) names
    Pairs(Vec<(String, String)>),
    File(String),
}

/// Amount of a lightness operation: a constant, or `scale · L / 100` read
/// per pixel from another image's real lightness
#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
#[serde(untagged)]
pub enum Amount {
    Constant(f32),
    From {
        from: Input,
        #[serde(default = "get_one", skip_serializing_if = "is_one")]
        scale: f32,
    },
}

#[derive(Debug, Deserialize, Serialize, Default, Clone, Copy, PartialEq)]
pub enum Direction {
    #[default]
    Horizontal,
    Vertical,
}

#[derive(Debug, Deserialize, Serialize, Clone, Copy, PartialEq)]
pub enum MirrorAxis {
    Horizontal,
    Vertical,
}

impl From<MirrorAxis> for Axis {
    fn from(value: MirrorAxis) -> Self {
        match value {
            MirrorAxis::Horizontal => Axis::Horizontal,
            MirrorAxis::Vertical => Axis::Vertical,
        }
    }
}

/// Nodes; the primary input (`input`, `base`) sets the output size,
/// secondary inputs (`Input`) are placed on it and wrap unless told not to
#[derive(Debug, Deserialize, Serialize, Clone, PartialEq)]
pub enum Op {
    // Sources
    Load {
        path: String,
    },
    Fill {
        width: usize,
        height: usize,
        index: u32,
    },
    /// A painted layer, kept in its own file
    Paint {
        /// Layer file; a parameter in it, such as {input_stem}, gives each
        /// texture its own layer. A missing file is an empty layer
        path: String,
        #[serde(default, skip_serializing_if = "is_default")]
        kind: PaintKind,
        /// Image setting the canvas size, shown under the paint
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reference: Option<String>,
        /// Canvas size without a reference
        width: usize,
        height: usize,
    },
    Gradient {
        width: usize,
        height: usize,
        range: String,
        from: f32,
        to: f32,
        #[serde(default, skip_serializing_if = "is_default")]
        direction: Direction,
    },
    // Ranges
    Remap {
        input: String,
        map: MapSource,
    },
    RemapBy {
        input: String,
        by: Input,
    },
    // Lightness
    Darken {
        input: String,
        amount: Amount,
    },
    Brighten {
        input: String,
        amount: Amount,
    },
    /// Spreads lightness away from a pivot, or pulls it in for negative
    /// amounts
    Contrast {
        input: String,
        amount: Amount,
        /// 0 to 1; without one, the middle of each pixel's range
        #[serde(default, skip_serializing_if = "Option::is_none")]
        pivot: Option<f32>,
    },
    Multiply {
        input: String,
        by: Input,
        /// 0 leaves the input unchanged, 1 multiplies fully
        #[serde(default = "get_one", skip_serializing_if = "is_one")]
        strength: f32,
    },
    Invert {
        input: String,
    },
    Noise {
        input: String,
        amount: Amount,
        #[serde(default, skip_serializing_if = "is_default")]
        seed: u32,
    },
    // Masks
    StepMask {
        input: String,
        lightness: f32,
    },
    RangeMask {
        input: String,
        ranges: Vec<String>,
    },
    Dither {
        input: String,
        #[serde(default, skip_serializing_if = "is_default")]
        pattern: DitherPattern,
        /// Shifts the pattern
        #[serde(default, skip_serializing_if = "is_default")]
        offset: (i64, i64),
    },
    /// Set where the input is not fully transparent
    AlphaMask {
        input: String,
    },
    Not {
        input: String,
    },
    And {
        input: String,
        with: Input,
    },
    Or {
        input: String,
        with: Input,
    },
    // Composition
    SetAlpha {
        input: String,
        mask: Input,
    },
    Combine {
        base: String,
        over: Input,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        mask: Option<Input>,
    },
    // Geometry
    ScaleInt {
        input: String,
        factor: usize,
    },
    Crop {
        input: String,
        /// May be negative while wrapping
        x: i64,
        y: i64,
        width: usize,
        height: usize,
        /// The region continues across the edges from the opposite side
        /// instead of having to lie inside the image
        #[serde(default, skip_serializing_if = "is_default")]
        wrap: bool,
    },
    Tile {
        input: String,
        width: usize,
        height: usize,
        #[serde(default, skip_serializing_if = "is_default")]
        at: (i64, i64),
    },
    Mirror {
        input: String,
        axis: MirrorAxis,
    },
    Rotate {
        input: String,
        quarter_turns: i32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Image,
    Mask,
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Kind::Image => write!(f, "an image"),
            Kind::Mask => write!(f, "a mask"),
        }
    }
}

/// An input of a node: the field holding it, the node it reads if any, and
/// the kind that node must produce. An empty node name in a pipeline means
/// the input is not connected
#[derive(Debug, Clone, PartialEq)]
pub struct InputSlot<'a> {
    pub field: &'static str,
    pub node: Option<&'a str>,
    pub kind: Kind,
    /// Whether the node works without this input
    pub optional: bool,
}

/// Node types by menu group, as written in pipeline files
pub const OP_GROUPS: &[(&str, &[&str])] = &[
    ("Sources", &["Load", "Paint", "Fill", "Gradient"]),
    ("Ranges", &["Remap", "RemapBy"]),
    ("Lightness", &["Darken", "Brighten", "Contrast", "Multiply", "Invert", "Noise"]),
    ("Masks", &["StepMask", "RangeMask", "Dither", "AlphaMask", "Not", "And", "Or"]),
    ("Composition", &["Combine", "SetAlpha"]),
    ("Geometry", &["ScaleInt", "Crop", "Tile", "Mirror", "Rotate"]),
];

impl Op {
    /// A node of type `name` with default settings, reading `image` and
    /// `mask` wherever it needs inputs; `range` is a palette range name
    pub fn create(name: &str, image: &str, mask: &str, range: &str) -> Option<Op> {
        let (image, mask) = (image.to_string(), mask.to_string());
        Some(match name {
            "Load" => Op::Load { path: String::new() },
            "Paint" => Op::Paint {
                path: String::new(),
                kind: PaintKind::Image,
                reference: None,
                width: 64,
                height: 64,
            },
            "Fill" => Op::Fill {
                width: 64,
                height: 64,
                index: 0,
            },
            "Gradient" => Op::Gradient {
                width: 64,
                height: 64,
                range: range.to_string(),
                from: 1f32,
                to: 0f32,
                direction: Direction::Horizontal,
            },
            "Remap" => Op::Remap {
                input: image,
                map: MapSource::Pairs(vec![]),
            },
            "RemapBy" => Op::RemapBy {
                by: Input::Name(image.clone()),
                input: image,
            },
            "Darken" => Op::Darken {
                input: image,
                amount: Amount::Constant(0.25),
            },
            "Brighten" => Op::Brighten {
                input: image,
                amount: Amount::Constant(0.25),
            },
            "Contrast" => Op::Contrast {
                input: image,
                amount: Amount::Constant(0.3),
                pivot: None,
            },
            "Multiply" => Op::Multiply {
                by: Input::Name(image.clone()),
                input: image,
                strength: 1f32,
            },
            "Invert" => Op::Invert { input: image },
            "Noise" => Op::Noise {
                input: image,
                amount: Amount::Constant(0.1),
                seed: 0,
            },
            "StepMask" => Op::StepMask {
                input: image,
                lightness: 0.5,
            },
            "RangeMask" => Op::RangeMask {
                input: image,
                ranges: vec![],
            },
            "Dither" => Op::Dither {
                input: image,
                pattern: DitherPattern::default(),
                offset: (0, 0),
            },
            "AlphaMask" => Op::AlphaMask { input: image },
            "SetAlpha" => Op::SetAlpha {
                input: image,
                mask: Input::Name(mask),
            },
            "Not" => Op::Not { input: mask },
            "And" => Op::And {
                with: Input::Name(mask.clone()),
                input: mask,
            },
            "Or" => Op::Or {
                with: Input::Name(mask.clone()),
                input: mask,
            },
            "Combine" => Op::Combine {
                over: Input::Name(image.clone()),
                base: image,
                mask: None,
            },
            "ScaleInt" => Op::ScaleInt {
                input: image,
                factor: 2,
            },
            "Crop" => Op::Crop {
                input: image,
                x: 0,
                y: 0,
                width: 32,
                height: 32,
                wrap: false,
            },
            "Tile" => Op::Tile {
                input: image,
                width: 128,
                height: 128,
                at: (0, 0),
            },
            "Mirror" => Op::Mirror {
                input: image,
                axis: MirrorAxis::Horizontal,
            },
            "Rotate" => Op::Rotate {
                input: image,
                quarter_turns: 1,
            },
            _ => return None,
        })
    }

    /// Every input the node type has, connected or not
    pub fn get_input_slots(&self) -> Vec<InputSlot<'_>> {
        use Kind::{Image, Mask};
        fn slot<'a>(field: &'static str, node: &'a str, kind: Kind) -> InputSlot<'a> {
            InputSlot {
                field,
                node: Some(node).filter(|node| !node.is_empty()),
                kind,
                optional: false,
            }
        }
        fn amount_slot(amount: &Amount) -> InputSlot<'_> {
            let node = match amount {
                Amount::Constant(_) => None,
                Amount::From { from, .. } => Some(from.get_node()).filter(|node| !node.is_empty()),
            };
            InputSlot {
                field: "amount",
                node,
                kind: Kind::Image,
                optional: true,
            }
        }
        match self {
            Op::Load { .. } | Op::Fill { .. } | Op::Gradient { .. } => vec![],
            Op::Paint { reference, .. } => vec![InputSlot {
                field: "reference",
                node: reference.as_deref().filter(|node| !node.is_empty()),
                kind: Image,
                optional: true,
            }],
            Op::Remap { input, .. }
            | Op::Invert { input }
            | Op::StepMask { input, .. }
            | Op::RangeMask { input, .. }
            | Op::Dither { input, .. }
            | Op::AlphaMask { input }
            | Op::ScaleInt { input, .. }
            | Op::Crop { input, .. }
            | Op::Tile { input, .. }
            | Op::Mirror { input, .. }
            | Op::Rotate { input, .. } => vec![slot("input", input, Image)],
            Op::Darken { input, amount }
            | Op::Brighten { input, amount }
            | Op::Contrast { input, amount, .. }
            | Op::Noise { input, amount, .. } => {
                vec![slot("input", input, Image), amount_slot(amount)]
            }
            Op::Multiply { input, by, .. } | Op::RemapBy { input, by } => {
                vec![slot("input", input, Image), slot("by", by.get_node(), Image)]
            }
            Op::SetAlpha { input, mask } => {
                vec![slot("input", input, Image), slot("mask", mask.get_node(), Mask)]
            }
            Op::Not { input } => vec![slot("input", input, Mask)],
            Op::And { input, with } | Op::Or { input, with } => {
                vec![slot("input", input, Mask), slot("with", with.get_node(), Mask)]
            }
            Op::Combine { base, over, mask } => vec![
                slot("base", base, Image),
                slot("over", over.get_node(), Image),
                InputSlot {
                    field: "mask",
                    node: mask.as_ref().map(Input::get_node).filter(|node| !node.is_empty()),
                    kind: Mask,
                    optional: true,
                },
            ],
        }
    }

    /// Connects input `field` to `node`, keeping its placement; returns
    /// whether the node has such an input
    pub fn set_input(&mut self, field: &str, node: &str) -> bool {
        let set_node = |input: &mut Input| match input {
            Input::Name(name) | Input::Placed { node: name, .. } => *name = node.to_string(),
        };
        match (self, field) {
            (
                Op::Remap { input, .. }
                | Op::Invert { input }
                | Op::StepMask { input, .. }
                | Op::RangeMask { input, .. }
                | Op::Dither { input, .. }
                | Op::AlphaMask { input }
                | Op::SetAlpha { input, .. }
                | Op::ScaleInt { input, .. }
                | Op::Crop { input, .. }
                | Op::Tile { input, .. }
                | Op::Mirror { input, .. }
                | Op::Rotate { input, .. }
                | Op::Darken { input, .. }
                | Op::Brighten { input, .. }
                | Op::Contrast { input, .. }
                | Op::Noise { input, .. }
                | Op::Multiply { input, .. }
                | Op::RemapBy { input, .. }
                | Op::Not { input }
                | Op::And { input, .. }
                | Op::Or { input, .. },
                "input",
            )
            | (Op::Combine { base: input, .. }, "base") => *input = node.to_string(),
            (
                Op::Darken { amount, .. }
                | Op::Brighten { amount, .. }
                | Op::Contrast { amount, .. }
                | Op::Noise { amount, .. },
                "amount",
            ) => match amount {
                Amount::From { from, .. } => set_node(from),
                Amount::Constant(_) => {
                    *amount = Amount::From {
                        from: Input::Name(node.to_string()),
                        scale: 1f32,
                    }
                }
            },
            (Op::Multiply { by, .. } | Op::RemapBy { by, .. }, "by") => set_node(by),
            (Op::And { with, .. } | Op::Or { with, .. }, "with") => set_node(with),
            (Op::Combine { over, .. }, "over") => set_node(over),
            (Op::SetAlpha { mask, .. }, "mask") => set_node(mask),
            (Op::Paint { reference, .. }, "reference") => *reference = Some(node.to_string()),
            (Op::Combine { mask, .. }, "mask") => match mask {
                Some(input) => set_node(input),
                None => *mask = Some(Input::Name(node.to_string())),
            },
            _ => return false,
        }
        true
    }

    /// Disconnects an input: optional ones are dropped, required ones are
    /// left empty; returns whether it was connected
    pub fn remove_input(&mut self, field: &str) -> bool {
        let connected = self
            .get_input_slots()
            .iter()
            .any(|slot| slot.field == field && slot.node.is_some());
        match (self, field) {
            (
                Op::Darken { amount, .. }
                | Op::Brighten { amount, .. }
                | Op::Contrast { amount, .. }
                | Op::Noise { amount, .. },
                "amount",
            ) if matches!(amount, Amount::From { .. }) =>
            {
                *amount = Amount::Constant(0.25);
                true
            }
            (Op::Combine { mask, .. }, "mask") if mask.is_some() => {
                *mask = None;
                true
            }
            (Op::Paint { reference, .. }, "reference") if reference.is_some() => {
                *reference = None;
                true
            }
            (op, field) if connected => op.set_input(field, ""),
            _ => false,
        }
    }

    /// Referenced nodes with the kind each must produce
    pub fn get_inputs(&self) -> Vec<(&str, Kind)> {
        self.get_input_slots()
            .into_iter()
            .filter_map(|slot| slot.node.map(|node| (node, slot.kind)))
            .collect()
    }

    /// The inputs as listed before input slots existed, to check slots
    /// against
    #[cfg(test)]
    pub(crate) fn get_inputs_by_field_for_test(&self) -> Vec<(&str, Kind)> {
        use Kind::{Image, Mask};
        match self {
            Op::Load { .. } | Op::Fill { .. } | Op::Gradient { .. } => vec![],
            Op::Paint { reference, .. } => reference.iter().map(|node| (node.as_str(), Image)).collect(),
            Op::Remap { input, .. }
            | Op::Invert { input }
            | Op::StepMask { input, .. }
            | Op::RangeMask { input, .. }
            | Op::Dither { input, .. }
            | Op::AlphaMask { input }
            | Op::ScaleInt { input, .. }
            | Op::Crop { input, .. }
            | Op::Tile { input, .. }
            | Op::Mirror { input, .. }
            | Op::Rotate { input, .. } => vec![(input, Image)],
            Op::SetAlpha { input, mask } => vec![(input, Image), (mask.get_node(), Mask)],
            Op::Darken { input, amount }
            | Op::Brighten { input, amount }
            | Op::Contrast { input, amount, .. }
            | Op::Noise { input, amount, .. } => match amount {
                Amount::Constant(_) => vec![(input, Image)],
                Amount::From { from, .. } => vec![(input, Image), (from.get_node(), Image)],
            },
            Op::Multiply { input, by, .. } | Op::RemapBy { input, by } => {
                vec![(input, Image), (by.get_node(), Image)]
            }
            Op::Not { input } => vec![(input, Mask)],
            Op::And { input, with } | Op::Or { input, with } => {
                vec![(input, Mask), (with.get_node(), Mask)]
            }
            Op::Combine { base, over, mask } => {
                let mut inputs = vec![(base.as_str(), Image), (over.get_node(), Image)];
                inputs.extend(mask.iter().map(|mask| (mask.get_node(), Mask)));
                inputs
            }
        }
    }

    /// The node type as written in pipeline files
    pub fn get_name(&self) -> &'static str {
        match self {
            Op::Load { .. } => "Load",
            Op::Fill { .. } => "Fill",
            Op::Paint { .. } => "Paint",
            Op::Gradient { .. } => "Gradient",
            Op::Remap { .. } => "Remap",
            Op::RemapBy { .. } => "RemapBy",
            Op::Darken { .. } => "Darken",
            Op::Brighten { .. } => "Brighten",
            Op::Contrast { .. } => "Contrast",
            Op::Noise { .. } => "Noise",
            Op::Multiply { .. } => "Multiply",
            Op::Invert { .. } => "Invert",
            Op::StepMask { .. } => "StepMask",
            Op::RangeMask { .. } => "RangeMask",
            Op::Dither { .. } => "Dither",
            Op::AlphaMask { .. } => "AlphaMask",
            Op::SetAlpha { .. } => "SetAlpha",
            Op::Not { .. } => "Not",
            Op::And { .. } => "And",
            Op::Or { .. } => "Or",
            Op::Combine { .. } => "Combine",
            Op::ScaleInt { .. } => "ScaleInt",
            Op::Crop { .. } => "Crop",
            Op::Tile { .. } => "Tile",
            Op::Mirror { .. } => "Mirror",
            Op::Rotate { .. } => "Rotate",
        }
    }

    /// Path templates of files the node reads
    pub fn get_file_templates(&self) -> Vec<&str> {
        match self {
            Op::Load { path } | Op::Paint { path, .. } => vec![path],
            Op::Remap {
                map: MapSource::File(map),
                ..
            } => vec![map],
            _ => vec![],
        }
    }

    pub fn get_output_kind(&self) -> Kind {
        match self {
            Op::Paint {
                kind: PaintKind::Mask,
                ..
            }
            | Op::StepMask { .. }
            | Op::RangeMask { .. }
            | Op::Dither { .. }
            | Op::AlphaMask { .. }
            | Op::Not { .. }
            | Op::And { .. }
            | Op::Or { .. } => Kind::Mask,
            _ => Kind::Image,
        }
    }
}
