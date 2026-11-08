//! Pipeline file format; see pipelines/README.md for the reference

use std::fmt;

use dpal::color_palette::{Axis, ImageFormat, Placement};
use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Pipeline {
    pub palette: PaletteSource,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub params: Vec<String>,
    /// In file order
    pub nodes: IndexMap<String, Op>,
    pub outputs: IndexMap<String, Output>,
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
        map: String,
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
    // Masks
    StepMask {
        input: String,
        lightness: f32,
    },
    RangeMask {
        input: String,
        ranges: Vec<String>,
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
        x: usize,
        y: usize,
        width: usize,
        height: usize,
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

impl Op {
    /// Referenced nodes with the kind each must produce
    pub fn get_inputs(&self) -> Vec<(&str, Kind)> {
        use Kind::{Image, Mask};
        match self {
            Op::Load { .. } | Op::Fill { .. } | Op::Gradient { .. } => vec![],
            Op::Remap { input, .. }
            | Op::Invert { input }
            | Op::StepMask { input, .. }
            | Op::RangeMask { input, .. }
            | Op::ScaleInt { input, .. }
            | Op::Crop { input, .. }
            | Op::Tile { input, .. }
            | Op::Mirror { input, .. }
            | Op::Rotate { input, .. } => vec![(input, Image)],
            Op::Darken { input, amount } | Op::Brighten { input, amount } => match amount {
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
            Op::Gradient { .. } => "Gradient",
            Op::Remap { .. } => "Remap",
            Op::RemapBy { .. } => "RemapBy",
            Op::Darken { .. } => "Darken",
            Op::Brighten { .. } => "Brighten",
            Op::Multiply { .. } => "Multiply",
            Op::Invert { .. } => "Invert",
            Op::StepMask { .. } => "StepMask",
            Op::RangeMask { .. } => "RangeMask",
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
            Op::Load { path } => vec![path],
            Op::Remap { map, .. } => vec![map],
            _ => vec![],
        }
    }

    pub fn get_output_kind(&self) -> Kind {
        match self {
            Op::StepMask { .. }
            | Op::RangeMask { .. }
            | Op::Not { .. }
            | Op::And { .. }
            | Op::Or { .. } => Kind::Mask,
            _ => Kind::Image,
        }
    }
}
