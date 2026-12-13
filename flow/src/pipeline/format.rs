//! Pipeline file format; see pipelines/README.md for the reference

use std::fmt;
use std::sync::Arc;

use palettecore::color_palette::{Axis, ImageFormat, Placement, ScaleFactor};

use super::number::{MathOp, Num, NumberSlot, RoundMode, SizeAxis, Unset};
use super::text::{PathPartKind, Txt};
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
    /// Nodes editors draw collapsed; not used for evaluation
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collapsed: Vec<String>,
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
        /// A template, or a text node giving the path
        path: Txt,
        #[serde(default, skip_serializing_if = "is_default")]
        format: OutputFormat,
    },
}

impl Output {
    /// The path template, also while a text node gives the path
    pub fn get_path(&self) -> &str {
        match self {
            Output::Path(path) => path,
            Output::Detailed { path, .. } => path.get_template(),
        }
    }
    /// The text node giving the path, if any
    pub fn get_path_node(&self) -> Option<&str> {
        match self {
            Output::Path(_) => None,
            Output::Detailed { path, .. } => path.get_node(),
        }
    }
    /// The path template in use: none while a text node gives the path
    pub fn get_active_template(&self) -> Option<&str> {
        match self {
            Output::Path(path) => Some(path),
            Output::Detailed { path, .. } => path.get_active_template(),
        }
    }
    /// Reads the path from text node `node`, or goes back to the template
    /// when `node` is empty
    pub fn set_path_node(&mut self, node: &str) {
        if let Output::Path(path) = self {
            *self = Output::Detailed {
                path: Txt::Value(std::mem::take(path)),
                format: OutputFormat::Auto,
            };
        }
        if let Output::Detailed { path, format } = self {
            match node.is_empty() {
                true => path.clear(),
                false => path.set_node(node),
            }
            if *format == OutputFormat::Auto && path.get_node().is_none() {
                *self = Output::Path(std::mem::take(path.get_template_mut()));
            }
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
        at: (Num<i64>, Num<i64>),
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

fn get_one() -> Num<f32> {
    Num::Value(1f32)
}

fn is_one(value: &Num<f32>) -> bool {
    *value == Num::Value(1f32)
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
                x: at.0.get(),
                y: at.1.get(),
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
    /// A value, or a number node
    Constant(Num<f32>),
    From {
        from: Input,
        #[serde(default = "get_one", skip_serializing_if = "is_one")]
        scale: Num<f32>,
    },
}

#[derive(Debug, Deserialize, Serialize, Default, Clone, Copy, PartialEq)]
pub enum Direction {
    #[default]
    Horizontal,
    Vertical,
}

/// How a gradient goes from `from` to `to` over its length
#[derive(Debug, Deserialize, Serialize, Default, Clone, Copy, PartialEq)]
pub enum Falloff {
    #[default]
    Linear,
    /// A quarter circle, steep at `from` and flat at `to`: a convex
    /// round seen from its edge, or a round lit from the front
    Circle,
    /// A quarter circle, flat at `from` and steep at `to`: Circle
    /// mirrored
    CircleReversed,
}

impl Falloff {
    /// The share of the way from `from` to `to` at `progress` (0 to 1)
    /// along the gradient
    pub fn apply(&self, progress: f32) -> f32 {
        let progress = progress.clamp(0f32, 1f32);
        match self {
            Falloff::Linear => progress,
            Falloff::Circle => (1f32 - (1f32 - progress).powi(2)).sqrt(),
            Falloff::CircleReversed => 1f32 - (1f32 - progress.powi(2)).sqrt(),
        }
    }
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
#[serde(deny_unknown_fields)]
pub enum Op {
    // Sources
    Load {
        /// A missing file gives no value, which a Fallback can replace
        path: Txt,
    },
    /// `input`, or `otherwise` where `input` has no value because a file
    /// it depends on is missing
    Fallback {
        kind: Kind,
        input: String,
        otherwise: String,
    },
    /// An input of a group, in group files only: what the node using the
    /// group connects to it
    Input {
        kind: Kind,
    },
    /// The nodes of a group file, used as one node; see `group.rs`
    Group {
        /// The group file, relative to this file
        path: String,
        /// Node connected to each input of the group; number inputs may
        /// be given a value instead
        #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
        inputs: IndexMap<String, Num<f64>>,
        /// Values of settings the group exposes, as RON
        #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
        settings: IndexMap<String, RonText>,
        /// What the group file holds, once read
        #[serde(skip)]
        shape: ShapeCache,
    },
    Fill {
        width: Num<usize>,
        height: Num<usize>,
        /// Fully transparent without one
        #[serde(default, skip_serializing_if = "Option::is_none")]
        index: Option<Num<u32>>,
    },
    /// A painted layer, kept in its own file
    Paint {
        /// Layer file; a parameter in it, such as {input_stem}, gives each
        /// texture its own layer. A missing file is an empty layer
        path: Txt,
        #[serde(default, skip_serializing_if = "is_default")]
        kind: PaintKind,
        /// Image setting the canvas size, shown under the paint
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reference: Option<String>,
        /// Canvas size without a reference
        width: Num<usize>,
        height: Num<usize>,
    },
    Gradient {
        width: Num<usize>,
        height: Num<usize>,
        range: String,
        from: Num<f32>,
        to: Num<f32>,
        #[serde(default, skip_serializing_if = "is_default")]
        direction: Direction,
        #[serde(default, skip_serializing_if = "is_default")]
        falloff: Falloff,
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
        pivot: Option<Num<f32>>,
    },
    Multiply {
        input: String,
        by: Input,
        /// 0 leaves the input unchanged, 1 multiplies fully
        #[serde(default = "get_one", skip_serializing_if = "is_one")]
        strength: Num<f32>,
    },
    Invert {
        input: String,
    },
    Noise {
        input: String,
        amount: Amount,
        #[serde(default, skip_serializing_if = "is_default")]
        seed: Num<u32>,
    },
    // Masks
    StepMask {
        input: String,
        lightness: Num<f32>,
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
        offset: (Num<i64>, Num<i64>),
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
    /// Nearest-pixel scaling by a factor per axis; reads the older
    /// `ScaleInt(input, factor)` as the same factor on both axes
    #[serde(alias = "ScaleInt")]
    Scale {
        input: String,
        #[serde(alias = "factor")]
        x: Num<ScaleFactor>,
        /// The same as `x` when left out
        #[serde(default, skip_serializing_if = "Option::is_none")]
        y: Option<Num<ScaleFactor>>,
    },
    Crop {
        input: String,
        /// May be negative while wrapping
        x: Num<i64>,
        y: Num<i64>,
        width: Num<usize>,
        height: Num<usize>,
        /// The region continues across the edges from the opposite side
        /// instead of having to lie inside the image
        #[serde(default, skip_serializing_if = "is_default")]
        wrap: bool,
    },
    Tile {
        input: String,
        width: Num<usize>,
        height: Num<usize>,
        #[serde(default, skip_serializing_if = "is_default")]
        at: (Num<i64>, Num<i64>),
    },
    Mirror {
        input: String,
        axis: MirrorAxis,
    },
    Rotate {
        input: String,
        quarter_turns: Num<i32>,
    },
    // Numbers
    Number {
        value: f64,
    },
    Math {
        op: MathOp,
        a: Num<f64>,
        b: Num<f64>,
    },
    Round {
        input: String,
        #[serde(default, skip_serializing_if = "is_default")]
        mode: RoundMode,
    },
    /// The width or height of an image
    Size {
        input: String,
        axis: SizeAxis,
    },
    // Text
    /// A template: `{param}` placeholders are filled in
    Text {
        value: String,
    },
    /// `first` followed by `second`
    Join {
        first: Txt,
        second: Txt,
    },
    PathPart {
        input: String,
        part: PathPartKind,
    },
    /// The characters from `start` up to `end`; negative positions count
    /// from the end
    Slice {
        input: String,
        #[serde(default, skip_serializing_if = "is_default")]
        start: Num<i64>,
        /// To the end without one
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end: Option<Num<i64>>,
    },
    /// Piece `index` of the input cut at every `separator`; negative
    /// indices count from the end
    Split {
        input: String,
        separator: Txt,
        #[serde(default, skip_serializing_if = "is_default")]
        index: Num<i64>,
    },
    Replace {
        input: String,
        from: Txt,
        to: Txt,
    },
    /// A number as text, rounded to a whole number (halves away from zero)
    /// and padded with zeros to at least `digits` digits; longer numbers
    /// are never cut
    Format {
        input: String,
        #[serde(default, skip_serializing_if = "is_default")]
        digits: Num<usize>,
    },
    /// Text as a number, such as "07" as 7
    Parse {
        input: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub enum Kind {
    Image,
    Mask,
    Number,
    Text,
}

impl fmt::Display for Kind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Kind::Image => write!(f, "an image"),
            Kind::Mask => write!(f, "a mask"),
            Kind::Number => write!(f, "a number"),
            Kind::Text => write!(f, "a text"),
        }
    }
}

/// An input of a node: the field holding it, the node it reads if any, and
/// the kind that node must produce. An empty node name in a pipeline means
/// the input is not connected
#[derive(Debug, Clone, PartialEq)]
pub struct InputSlot<'a> {
    pub field: &'a str,
    pub node: Option<&'a str>,
    pub kind: Kind,
    /// Whether the node works without this input
    pub optional: bool,
    /// Another kind it takes: an amount reads an image or a number
    pub alternative: Option<Kind>,
}

/// Node types by menu group, as written in pipeline files
pub const OP_GROUPS: &[(&str, &[&str])] = &[
    ("Sources", &["Load", "Fallback", "Paint", "Fill", "Gradient"]),
    ("Ranges", &["Remap", "RemapBy"]),
    ("Lightness", &["Darken", "Brighten", "Contrast", "Multiply", "Invert", "Noise"]),
    ("Masks", &["StepMask", "RangeMask", "Dither", "AlphaMask", "Not", "And", "Or"]),
    ("Composition", &["Combine", "SetAlpha"]),
    ("Geometry", &["Scale", "Crop", "Tile", "Mirror", "Rotate"]),
    ("Numbers", &["Number", "Math", "Round", "Size"]),
    ("Text", &["Text", "Join", "PathPart", "Slice", "Split", "Replace", "Format", "Parse"]),
    ("Groups", &["Group", "Input"]),
];

impl Op {
    /// A node of type `name` with default settings, reading `image` and
    /// `mask` wherever it needs inputs; `range` is a palette range name
    pub fn create(name: &str, image: &str, mask: &str, range: &str) -> Option<Op> {
        let (image, mask) = (image.to_string(), mask.to_string());
        Some(match name {
            "Load" => Op::Load { path: Txt::default() },
            "Fallback" => Op::Fallback {
                kind: Kind::Image,
                input: image,
                otherwise: String::new(),
            },
            "Paint" => Op::Paint {
                path: Txt::default(),
                kind: PaintKind::Image,
                reference: None,
                width: Num::Value(64),
                height: Num::Value(64),
            },
            "Fill" => Op::Fill {
                width: Num::Value(64),
                height: Num::Value(64),
                index: Some(Num::Value(0)),
            },
            "Gradient" => Op::Gradient {
                width: Num::Value(64),
                height: Num::Value(64),
                range: range.to_string(),
                from: Num::Value(1f32),
                to: Num::Value(0f32),
                direction: Direction::Horizontal,
                falloff: Falloff::Linear,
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
                amount: Amount::Constant(Num::Value(0.25)),
            },
            "Brighten" => Op::Brighten {
                input: image,
                amount: Amount::Constant(Num::Value(0.25)),
            },
            "Contrast" => Op::Contrast {
                input: image,
                amount: Amount::Constant(Num::Value(0.3)),
                pivot: None,
            },
            "Multiply" => Op::Multiply {
                by: Input::Name(image.clone()),
                input: image,
                strength: Num::Value(1f32),
            },
            "Invert" => Op::Invert { input: image },
            "Noise" => Op::Noise {
                input: image,
                amount: Amount::Constant(Num::Value(0.1)),
                seed: Num::Value(0),
            },
            "StepMask" => Op::StepMask {
                input: image,
                lightness: Num::Value(0.5),
            },
            "RangeMask" => Op::RangeMask {
                input: image,
                ranges: vec![],
            },
            "Dither" => Op::Dither {
                input: image,
                pattern: DitherPattern::default(),
                offset: Default::default(),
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
            "Scale" => Op::Scale {
                input: image,
                x: Num::Value(ScaleFactor::create_whole(2)?),
                y: Some(Num::Value(ScaleFactor::create_whole(2)?)),
            },
            "Crop" => Op::Crop {
                input: image,
                x: Num::Value(0),
                y: Num::Value(0),
                width: Num::Value(32),
                height: Num::Value(32),
                wrap: false,
            },
            "Tile" => Op::Tile {
                input: image,
                width: Num::Value(128),
                height: Num::Value(128),
                at: Default::default(),
            },
            "Mirror" => Op::Mirror {
                input: image,
                axis: MirrorAxis::Horizontal,
            },
            "Rotate" => Op::Rotate {
                input: image,
                quarter_turns: Num::Value(1),
            },
            "Number" => Op::Number { value: 1f64 },
            "Math" => Op::Math {
                op: MathOp::Add,
                a: Num::Value(0f64),
                b: Num::Value(0f64),
            },
            "Round" => Op::Round {
                input: String::new(),
                mode: RoundMode::Nearest,
            },
            "Size" => Op::Size {
                input: image,
                axis: SizeAxis::Width,
            },
            "Group" => Op::Group {
                path: String::new(),
                inputs: IndexMap::new(),
                settings: IndexMap::new(),
                shape: ShapeCache::default(),
            },
            "Input" => Op::Input { kind: Kind::Image },
            "Text" => Op::Text { value: String::new() },
            "Join" => Op::Join {
                first: Txt::default(),
                second: Txt::default(),
            },
            "PathPart" => Op::PathPart {
                input: String::new(),
                part: PathPartKind::Stem,
            },
            "Slice" => Op::Slice {
                input: String::new(),
                start: Num::Value(0),
                end: None,
            },
            "Split" => Op::Split {
                input: String::new(),
                separator: Txt::from("_"),
                index: Num::Value(0),
            },
            "Replace" => Op::Replace {
                input: String::new(),
                from: Txt::default(),
                to: Txt::default(),
            },
            "Format" => Op::Format {
                input: String::new(),
                digits: Num::Value(2),
            },
            "Parse" => Op::Parse { input: String::new() },
            _ => return None,
        })
    }

    /// Every input the node has, connected or not: those of its type, then
    /// every numeric setting, which a number node can override, then every
    /// text setting, which a text node can override
    pub fn get_input_slots(&self) -> Vec<InputSlot<'_>> {
        let mut slots = self.get_main_slots();
        let texts: Vec<InputSlot<'_>> = self
            .get_texts()
            .into_iter()
            .map(|(field, text)| InputSlot {
                field,
                node: text.get_node(),
                kind: Kind::Text,
                optional: true,
                alternative: None,
            })
            .collect();
        for (field, number) in self.get_numbers() {
            // The amount has an input of its own, for images and numbers
            if field == "amount" {
                continue;
            }
            slots.push(InputSlot {
                field,
                node: number.get_node(),
                kind: Kind::Number,
                optional: true,
                alternative: None,
            });
        }
        slots.extend(texts);
        slots
    }

    /// Every text setting, by field
    pub fn get_texts(&self) -> Vec<(&'static str, &Txt)> {
        match self {
            Op::Load { path } | Op::Paint { path, .. } => vec![("path", path)],
            Op::Join { first, second } => vec![("first", first), ("second", second)],
            Op::Split { separator, .. } => vec![("separator", separator)],
            Op::Replace { from, to, .. } => vec![("from", from), ("to", to)],
            _ => vec![],
        }
    }

    /// `get_texts`, to change them
    pub fn get_texts_mut(&mut self) -> Vec<(&'static str, &mut Txt)> {
        match self {
            Op::Load { path } | Op::Paint { path, .. } => vec![("path", path)],
            Op::Join { first, second } => vec![("first", first), ("second", second)],
            Op::Split { separator, .. } => vec![("separator", separator)],
            Op::Replace { from, to, .. } => vec![("from", from), ("to", to)],
            _ => vec![],
        }
    }

    /// The node with every text setting filled in: templates expanded with
    /// `expand`, settings reading a node set to that node's text, from
    /// `get_text`. Text nodes' own templates are expanded too
    pub fn resolve_texts(
        &self,
        expand: &dyn Fn(&str) -> Result<String, String>,
        get_text: &dyn Fn(&str) -> Option<String>,
    ) -> Result<Op, String> {
        let mut op = self.clone();
        for (field, text) in op.get_texts_mut() {
            let value = match text.get_node() {
                Some(node) => get_text(node).ok_or_else(|| format!("{field}: \"{node}\" has no text"))?,
                None => expand(text.get_template()).map_err(|problem| format!("{field}: {problem}"))?,
            };
            *text = Txt::Value(value);
        }
        if let Op::Text { value } = &mut op {
            *value = expand(value)?;
        }
        Ok(op)
    }

    fn get_main_slots(&self) -> Vec<InputSlot<'_>> {
        use Kind::{Image, Mask, Number};
        fn slot<'a>(field: &'a str, node: &'a str, kind: Kind) -> InputSlot<'a> {
            InputSlot {
                field,
                node: Some(node).filter(|node| !node.is_empty()),
                kind,
                optional: false,
                alternative: None,
            }
        }
        /// A number node gives one amount, an image one per pixel
        fn amount_slot(amount: &Amount) -> InputSlot<'_> {
            let (node, kind, alternative) = match amount {
                Amount::Constant(number) => (number.get_node(), Kind::Number, Kind::Image),
                Amount::From { from, .. } => {
                    (Some(from.get_node()).filter(|node| !node.is_empty()), Kind::Image, Kind::Number)
                }
            };
            InputSlot {
                field: "amount",
                kind,
                node,
                optional: true,
                alternative: Some(alternative),
            }
        }
        fn get_node(number: Option<&Num<f64>>) -> &str {
            match number {
                Some(Num::Node(node) | Num::Linked { node, .. }) => node.as_str(),
                _ => "",
            }
        }
        match self {
            Op::Load { .. }
            | Op::Fill { .. }
            | Op::Gradient { .. }
            | Op::Input { .. }
            | Op::Number { .. }
            | Op::Math { .. }
            | Op::Text { .. }
            | Op::Join { .. } => vec![],
            Op::Round { input, .. } | Op::Format { input, .. } => vec![slot("input", input, Number)],
            Op::PathPart { input, .. }
            | Op::Slice { input, .. }
            | Op::Split { input, .. }
            | Op::Replace { input, .. }
            | Op::Parse { input } => {
                vec![slot("input", input, Kind::Text)]
            }
            Op::Fallback { kind, input, otherwise } => vec![slot("input", input, *kind), slot("otherwise", otherwise, *kind)],
            Op::Size { input, .. } => vec![slot("input", input, Image)],
            // The group's inputs once its file is read, otherwise those
            // connected
            Op::Group { inputs, shape, .. } => match &shape.0 {
                Some(shape) => shape
                    .inputs
                    .iter()
                    .map(|(name, kind)| slot(name, get_node(inputs.get(name)), *kind))
                    .collect(),
                None => inputs.iter().map(|(name, node)| slot(name, get_node(Some(node)), Image)).collect(),
            },
            Op::Paint { reference, .. } => vec![InputSlot {
                field: "reference",
                node: reference.as_deref().filter(|node| !node.is_empty()),
                kind: Image,
                optional: true,
                alternative: None,
            }],
            Op::Remap { input, .. }
            | Op::Invert { input }
            | Op::StepMask { input, .. }
            | Op::RangeMask { input, .. }
            | Op::Dither { input, .. }
            | Op::AlphaMask { input }
            | Op::Scale { input, .. }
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
                    alternative: None,
                },
            ],
        }
    }

    /// Connects input `field` to `node`, keeping its placement; returns
    /// whether the node has such an input
    pub fn set_input(&mut self, field: &str, node: &str) -> bool {
        // Numeric settings, and an amount already reading a number
        let number_amount = matches!(
            self,
            Op::Darken { amount: Amount::Constant(Num::Node(_)), .. }
                | Op::Brighten { amount: Amount::Constant(Num::Node(_)), .. }
                | Op::Contrast { amount: Amount::Constant(Num::Node(_)), .. }
                | Op::Noise { amount: Amount::Constant(Num::Node(_)), .. }
        );
        // An input placed nowhere is placed to give its position a node
        if !node.is_empty()
            && let Some(prefix) = field.strip_suffix(".at.x").or_else(|| field.strip_suffix(".at.y"))
        {
            self.place_input(prefix);
        }
        if let Some((_, text)) = self.get_texts_mut().into_iter().find(|(name, _)| *name == field) {
            match node.is_empty() {
                true => text.clear(),
                false => text.set_node(node),
            }
            return true;
        }
        if (field != "amount" || number_amount)
            && let Some((_, number)) = self.get_numbers_mut().into_iter().find(|(name, _)| *name == field)
        {
            match node.is_empty() {
                true => number.clear(),
                false => number.set_node(node),
            }
            return true;
        }
        let set_node = |input: &mut Input| match input {
            Input::Name(name) | Input::Placed { node: name, .. } => *name = node.to_string(),
        };
        match (self, field) {
            (
                Op::Round { input, .. }
                | Op::Size { input, .. }
                | Op::Format { input, .. }
                | Op::Parse { input }
                | Op::PathPart { input, .. }
                | Op::Slice { input, .. }
                | Op::Split { input, .. }
                | Op::Replace { input, .. }
                | Op::Fallback { input, .. },
                "input",
            )
            | (Op::Fallback { otherwise: input, .. }, "otherwise") => *input = node.to_string(),
            (
                Op::Remap { input, .. }
                | Op::Invert { input }
                | Op::StepMask { input, .. }
                | Op::RangeMask { input, .. }
                | Op::Dither { input, .. }
                | Op::AlphaMask { input }
                | Op::SetAlpha { input, .. }
                | Op::Scale { input, .. }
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
                        scale: Num::Value(1f32),
                    }
                }
            },
            (Op::Multiply { by, .. } | Op::RemapBy { by, .. }, "by") => set_node(by),
            (Op::And { with, .. } | Op::Or { with, .. }, "with") => set_node(with),
            (Op::Combine { over, .. }, "over") => set_node(over),
            (Op::SetAlpha { mask, .. }, "mask") => set_node(mask),
            (Op::Paint { reference, .. }, "reference") => *reference = Some(node.to_string()),
            (Op::Group { inputs, shape, .. }, field)
                if inputs.contains_key(field)
                    || shape.0.as_ref().is_some_and(|shape| shape.inputs.iter().any(|(name, _)| name == field)) =>
            {
                match node.is_empty() {
                    true => inputs.shift_remove(field),
                    false => inputs.insert(field.to_string(), Num::Node(node.to_string())),
                };
            }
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
            ) if !matches!(amount, Amount::Constant(Num::Value(_))) =>
            {
                match amount {
                    Amount::Constant(number) => number.clear(),
                    Amount::From { .. } => *amount = Amount::Constant(Num::Value(0.25)),
                }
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

    /// Turns secondary input `field` from a name into a placed input at
    /// (0, 0), which reads the same
    fn place_input(&mut self, field: &str) {
        let input = match (self, field) {
            (Op::Multiply { by, .. } | Op::RemapBy { by, .. }, "by") => by,
            (Op::And { with, .. } | Op::Or { with, .. }, "with") => with,
            (Op::SetAlpha { mask, .. }, "mask") => mask,
            (Op::Combine { over, .. }, "over") => over,
            (Op::Combine { mask: Some(mask), .. }, "mask") => mask,
            (
                Op::Darken { amount, .. }
                | Op::Brighten { amount, .. }
                | Op::Contrast { amount, .. }
                | Op::Noise { amount, .. },
                "amount",
            ) => match amount {
                Amount::From { from, .. } => from,
                Amount::Constant(_) => return,
            },
            _ => return,
        };
        if let Input::Name(node) = input {
            *input = Input::Placed {
                node: std::mem::take(node),
                at: Default::default(),
                wrap: true,
            };
        }
    }

    /// Connects a numeric setting to number node `node`; unlike
    /// `set_input`, an amount reads it as a number, not as an image
    pub fn set_number_input(&mut self, field: &str, node: &str) -> bool {
        match self {
            Op::Darken { amount, .. } | Op::Brighten { amount, .. } | Op::Contrast { amount, .. } | Op::Noise { amount, .. }
                if field == "amount" =>
            {
                match amount {
                    // The constant stays, to return to
                    Amount::Constant(number) => number.set_node(node),
                    Amount::From { .. } => *amount = Amount::Constant(Num::Node(node.to_string())),
                }
                true
            }
            _ => self.set_input(field, node),
        }
    }

    /// Every numeric setting, by field (`at.x` for a part of a pair,
    /// `over.at.x` for an input's placement)
    pub fn get_numbers(&self) -> Vec<(&'static str, &dyn NumberSlot)> {
        fn placed<'a>(input: &'a Input, x: &'static str, y: &'static str) -> Vec<(&'static str, &'a dyn NumberSlot)> {
            match input {
                Input::Placed { at, .. } => vec![(x, &at.0 as &dyn NumberSlot), (y, &at.1)],
                // Placed nowhere yet: connecting places it
                Input::Name(_) => vec![(x, &Unset as &dyn NumberSlot), (y, &Unset)],
            }
        }
        fn amount_numbers(amount: &Amount) -> Vec<(&'static str, &dyn NumberSlot)> {
            match amount {
                Amount::Constant(value) => vec![("amount", value as &dyn NumberSlot)],
                Amount::From { from, scale } => {
                    let mut numbers = vec![("amount.scale", scale as &dyn NumberSlot)];
                    numbers.extend(placed(from, "amount.at.x", "amount.at.y"));
                    numbers
                }
            }
        }
        match self {
            Op::Fill { width, height, index } => vec![("width", width as &dyn NumberSlot), ("height", height), ("index", index)],
            Op::Slice { start, end, .. } => vec![("start", start as &dyn NumberSlot), ("end", end)],
            Op::Split { index, .. } => vec![("index", index as &dyn NumberSlot)],
            Op::Format { digits, .. } => vec![("digits", digits as &dyn NumberSlot)],
            Op::Paint { width, height, .. } => vec![("width", width as &dyn NumberSlot), ("height", height)],
            Op::Gradient { width, height, from, to, .. } => {
                vec![("width", width as &dyn NumberSlot), ("height", height), ("from", from), ("to", to)]
            }
            Op::Darken { amount, .. } | Op::Brighten { amount, .. } => amount_numbers(amount),
            Op::Contrast { amount, pivot, .. } => {
                let mut numbers = amount_numbers(amount);
                numbers.push(("pivot", pivot as &dyn NumberSlot));
                numbers
            }
            Op::Noise { amount, seed, .. } => {
                let mut numbers = amount_numbers(amount);
                numbers.push(("seed", seed));
                numbers
            }
            Op::Multiply { by, strength, .. } => {
                let mut numbers = vec![("strength", strength as &dyn NumberSlot)];
                numbers.extend(placed(by, "by.at.x", "by.at.y"));
                numbers
            }
            Op::RemapBy { by, .. } => placed(by, "by.at.x", "by.at.y"),
            Op::StepMask { lightness, .. } => vec![("lightness", lightness as &dyn NumberSlot)],
            Op::Dither { offset, .. } => vec![("offset.x", &offset.0 as &dyn NumberSlot), ("offset.y", &offset.1)],
            Op::And { with, .. } | Op::Or { with, .. } => placed(with, "with.at.x", "with.at.y"),
            Op::SetAlpha { mask, .. } => placed(mask, "mask.at.x", "mask.at.y"),
            Op::Combine { over, mask, .. } => {
                let mut numbers = placed(over, "over.at.x", "over.at.y");
                if let Some(mask) = mask {
                    numbers.extend(placed(mask, "mask.at.x", "mask.at.y"));
                }
                numbers
            }
            Op::Scale { x, y, .. } => {
                let mut numbers = vec![("x", x as &dyn NumberSlot)];
                numbers.push(("y", y as &dyn NumberSlot));
                numbers
            }
            Op::Crop { x, y, width, height, .. } => {
                vec![("x", x as &dyn NumberSlot), ("y", y), ("width", width), ("height", height)]
            }
            Op::Tile { width, height, at, .. } => {
                vec![("width", width as &dyn NumberSlot), ("height", height), ("at.x", &at.0), ("at.y", &at.1)]
            }
            Op::Rotate { quarter_turns, .. } => vec![("quarter_turns", quarter_turns as &dyn NumberSlot)],
            Op::Math { a, b, .. } => vec![("a", a as &dyn NumberSlot), ("b", b)],
            _ => vec![],
        }
    }

    /// `get_numbers`, to change them
    pub fn get_numbers_mut(&mut self) -> Vec<(&'static str, &mut dyn NumberSlot)> {
        fn placed<'a>(input: &'a mut Input, x: &'static str, y: &'static str) -> Vec<(&'static str, &'a mut dyn NumberSlot)> {
            match input {
                Input::Placed { at, .. } => vec![(x, &mut at.0 as &mut dyn NumberSlot), (y, &mut at.1)],
                Input::Name(_) => vec![],
            }
        }
        fn amount_numbers(amount: &mut Amount) -> Vec<(&'static str, &mut dyn NumberSlot)> {
            match amount {
                Amount::Constant(value) => vec![("amount", value as &mut dyn NumberSlot)],
                Amount::From { from, scale } => {
                    let mut numbers = vec![("amount.scale", scale as &mut dyn NumberSlot)];
                    numbers.extend(placed(from, "amount.at.x", "amount.at.y"));
                    numbers
                }
            }
        }
        match self {
            Op::Fill { width, height, index } => {
                vec![("width", width as &mut dyn NumberSlot), ("height", height), ("index", index)]
            }
            Op::Slice { start, end, .. } => vec![("start", start as &mut dyn NumberSlot), ("end", end)],
            Op::Split { index, .. } => vec![("index", index as &mut dyn NumberSlot)],
            Op::Format { digits, .. } => vec![("digits", digits as &mut dyn NumberSlot)],
            Op::Paint { width, height, .. } => vec![("width", width as &mut dyn NumberSlot), ("height", height)],
            Op::Gradient { width, height, from, to, .. } => {
                vec![("width", width as &mut dyn NumberSlot), ("height", height), ("from", from), ("to", to)]
            }
            Op::Darken { amount, .. } | Op::Brighten { amount, .. } => amount_numbers(amount),
            Op::Contrast { amount, pivot, .. } => {
                let mut numbers = amount_numbers(amount);
                numbers.push(("pivot", pivot as &mut dyn NumberSlot));
                numbers
            }
            Op::Noise { amount, seed, .. } => {
                let mut numbers = amount_numbers(amount);
                numbers.push(("seed", seed));
                numbers
            }
            Op::Multiply { by, strength, .. } => {
                let mut numbers = vec![("strength", strength as &mut dyn NumberSlot)];
                numbers.extend(placed(by, "by.at.x", "by.at.y"));
                numbers
            }
            Op::RemapBy { by, .. } => placed(by, "by.at.x", "by.at.y"),
            Op::StepMask { lightness, .. } => vec![("lightness", lightness as &mut dyn NumberSlot)],
            Op::Dither { offset, .. } => {
                vec![("offset.x", &mut offset.0 as &mut dyn NumberSlot), ("offset.y", &mut offset.1)]
            }
            Op::And { with, .. } | Op::Or { with, .. } => placed(with, "with.at.x", "with.at.y"),
            Op::SetAlpha { mask, .. } => placed(mask, "mask.at.x", "mask.at.y"),
            Op::Combine { over, mask, .. } => {
                let mut numbers = placed(over, "over.at.x", "over.at.y");
                if let Some(mask) = mask {
                    numbers.extend(placed(mask, "mask.at.x", "mask.at.y"));
                }
                numbers
            }
            Op::Scale { x, y, .. } => {
                let mut numbers = vec![("x", x as &mut dyn NumberSlot)];
                numbers.push(("y", y as &mut dyn NumberSlot));
                numbers
            }
            Op::Crop { x, y, width, height, .. } => {
                vec![("x", x as &mut dyn NumberSlot), ("y", y), ("width", width), ("height", height)]
            }
            Op::Tile { width, height, at, .. } => {
                vec![("width", width as &mut dyn NumberSlot), ("height", height), ("at.x", &mut at.0), ("at.y", &mut at.1)]
            }
            Op::Rotate { quarter_turns, .. } => vec![("quarter_turns", quarter_turns as &mut dyn NumberSlot)],
            Op::Math { a, b, .. } => vec![("a", a as &mut dyn NumberSlot), ("b", b)],
            _ => vec![],
        }
    }

    /// The node with every numeric setting reading a node set to that
    /// node's number, from `get_number`
    pub fn resolve_numbers(&self, get_number: &dyn Fn(&str) -> Option<f64>) -> Result<Op, String> {
        let mut op = self.clone();
        for (field, number) in op.get_numbers_mut() {
            if let Some(node) = number.get_node().map(str::to_string) {
                let value = get_number(&node).ok_or_else(|| format!("{field}: \"{node}\" has no number"))?;
                number.set_number(value).map_err(|problem| format!("{field}: {problem}"))?;
            }
        }
        Ok(op)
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
        use Kind::{Image, Mask, Number};
        match self {
            Op::Load { .. } | Op::Fill { .. } | Op::Gradient { .. } | Op::Input { .. } | Op::Number { .. } | Op::Text { .. } | Op::Join { .. } => vec![],
            Op::PathPart { input, .. }
            | Op::Slice { input, .. }
            | Op::Split { input, .. }
            | Op::Replace { input, .. }
            | Op::Parse { input } => {
                vec![(input, Kind::Text)]
            }
            Op::Format { input, digits } => std::iter::once((input.as_str(), Number))
                .chain(digits.get_node().map(|node| (node, Number)))
                .collect(),
            Op::Fallback { kind, input, otherwise } => vec![(input, *kind), (otherwise, *kind)],
            Op::Math { a, b, .. } => [a, b]
                .into_iter()
                .filter_map(|number| match number {
                    Num::Node(node) | Num::Linked { node, .. } => Some((node.as_str(), Number)),
                    Num::Value(_) => None,
                })
                .collect(),
            Op::Round { input, .. } => vec![(input, Number)],
            Op::Size { input, .. } => vec![(input, Image)],
            Op::Group { inputs, .. } => inputs
                .values()
                .filter_map(|node| match node {
                    Num::Node(node) | Num::Linked { node, .. } => Some((node.as_str(), Image)),
                    Num::Value(_) => None,
                })
                .collect(),
            Op::Paint { reference, .. } => reference.iter().map(|node| (node.as_str(), Image)).collect(),
            Op::Remap { input, .. }
            | Op::Invert { input }
            | Op::StepMask { input, .. }
            | Op::RangeMask { input, .. }
            | Op::Dither { input, .. }
            | Op::AlphaMask { input }
            | Op::Scale { input, .. }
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
            Op::Fallback { .. } => "Fallback",
            Op::Text { .. } => "Text",
            Op::Join { .. } => "Join",
            Op::PathPart { .. } => "PathPart",
            Op::Slice { .. } => "Slice",
            Op::Split { .. } => "Split",
            Op::Replace { .. } => "Replace",
            Op::Format { .. } => "Format",
            Op::Parse { .. } => "Parse",
            Op::Input { .. } => "Input",
            Op::Group { .. } => "Group",
            Op::Number { .. } => "Number",
            Op::Math { .. } => "Math",
            Op::Round { .. } => "Round",
            Op::Size { .. } => "Size",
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
            Op::Scale { .. } => "Scale",
            Op::Crop { .. } => "Crop",
            Op::Tile { .. } => "Tile",
            Op::Mirror { .. } => "Mirror",
            Op::Rotate { .. } => "Rotate",
        }
    }

    /// The same templates, to change them
    pub fn get_file_templates_mut(&mut self) -> Vec<&mut String> {
        match self {
            Op::Load { path } | Op::Paint { path, .. } => vec![path.get_template_mut()],
            Op::Remap {
                map: MapSource::File(map),
                ..
            } => vec![map],
            _ => vec![],
        }
    }

    /// Path templates of files the node reads, also those a text node
    /// overrides
    pub fn get_file_templates(&self) -> Vec<&str> {
        match self {
            Op::Load { path } | Op::Paint { path, .. } => vec![path.get_template()],
            Op::Remap {
                map: MapSource::File(map),
                ..
            } => vec![map],
            _ => vec![],
        }
    }

    /// The files the node reads, in order: each a template or the text
    /// node giving its path
    pub fn get_files(&self) -> Vec<FileSource<'_>> {
        match self {
            Op::Load { path } | Op::Paint { path, .. } => vec![match path.get_node() {
                Some(node) => FileSource::Node(node),
                None => FileSource::Template(path.get_template()),
            }],
            Op::Remap {
                map: MapSource::File(map),
                ..
            } => vec![FileSource::Template(map)],
            _ => vec![],
        }
    }

    /// Every template the node fills in: paths and text settings not
    /// given by a node, and a Text node's value
    pub fn get_active_templates(&self) -> Vec<&str> {
        let mut templates: Vec<&str> = match self {
            Op::Remap {
                map: MapSource::File(map),
                ..
            } => vec![map],
            Op::Text { value } => vec![value],
            _ => vec![],
        };
        templates.extend(self.get_texts().into_iter().filter_map(|(_, text)| text.get_active_template()));
        templates
    }

    /// Whether the node fails with `NodeError::Missing` when a file it reads
    /// does not exist; a Paint layer without a file is empty instead
    pub fn needs_files(&self) -> bool {
        !matches!(self, Op::Paint { .. })
    }

    /// Kind of the node's result; a group's first output
    pub fn get_output_kind(&self) -> Kind {
        match self {
            Op::Input { kind } | Op::Fallback { kind, .. } => *kind,
            Op::Number { .. } | Op::Math { .. } | Op::Round { .. } | Op::Size { .. } | Op::Parse { .. } => Kind::Number,
            Op::Text { .. }
            | Op::Join { .. }
            | Op::PathPart { .. }
            | Op::Slice { .. }
            | Op::Split { .. }
            | Op::Replace { .. }
            | Op::Format { .. } => {
                Kind::Text
            }
            Op::Group { shape, .. } => shape
                .0
                .as_ref()
                .and_then(|shape| shape.outputs.first())
                .map_or(Kind::Image, |(_, kind)| *kind),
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

/// A file a node reads: a path template, or the text node giving the path
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FileSource<'a> {
    Template(&'a str),
    Node(&'a str),
}

/// RON text kept as written, such as a value of a group setting
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RonText(pub String);

impl Serialize for RonText {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let raw = ron::value::RawValue::from_ron(&self.0).map_err(serde::ser::Error::custom)?;
        raw.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for RonText {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = Box::<ron::value::RawValue>::deserialize(deserializer)?;
        Ok(RonText(raw.get_ron().trim().to_string()))
    }
}

/// What a group file offers to the node using it: inputs and outputs with
/// their kinds, and the settings it exposes
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GroupShape {
    pub inputs: Vec<(String, Kind)>,
    pub outputs: Vec<(String, Kind)>,
    /// Name, node and field of each exposed setting
    pub settings: Vec<(String, String, String)>,
}

/// A group's shape once its file is read; not saved, and not part of what
/// makes two nodes equal
#[derive(Debug, Clone, Default)]
pub struct ShapeCache(pub Option<Arc<GroupShape>>);

impl PartialEq for ShapeCache {
    fn eq(&self, _: &ShapeCache) -> bool {
        true
    }
}
