//! Evaluating a pipeline, keeping each node's result between evaluations
//! so that an edit only recomputes what depends on it

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use palettecore::LoadedImage;
use palettecore::color_palette::{
    Amounts, ImageFormat, IndexedImage, LightnessOp, Mask, MaskType, Palette, PaletteError,
    PaletteIndex, PaletteMapping, PaletteRangeName, RangeId, RangeSelector,
};

use super::format::{Amount, Direction, FileSource, Input, MapSource, Op, PaintKind, Pipeline};
use super::number::{Num, SizeAxis};
use super::dither::create_dither_mask;
use super::layer::Layer;
use super::noise::get_noise;
use super::template::{expand_template, get_template_keys};
use super::text::{format_number, parse_number, replace_text, slice_text, split_text};

pub enum Value {
    Image(IndexedImage),
    Mask(Mask),
    Number(f64),
    Text(String),
}

/// Why a node has no value
#[derive(Debug, Clone, PartialEq)]
pub enum NodeError {
    /// The node itself failed
    Failed(String),
    /// A file the node reads does not exist
    Missing { path: PathBuf },
    /// An input of the node has no value; `missing` is the file whose
    /// absence caused it, when that is the only cause
    Blocked { input: String, missing: Option<PathBuf> },
    /// A required input is not connected to any node
    Unconnected { field: String },
    /// A path of the node uses a parameter without a value
    MissingParam { param: String },
}

impl fmt::Display for NodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NodeError::Failed(problem) => write!(f, "{problem}"),
            NodeError::Missing { path } => write!(f, "{} does not exist", path.display()),
            NodeError::Blocked { input, missing: None } => write!(f, "input \"{input}\" has no value"),
            NodeError::Blocked { input, missing: Some(path) } => {
                write!(f, "input \"{input}\" has no value: {} does not exist", path.display())
            }
            NodeError::Unconnected { field } => write!(f, "input \"{field}\" is not connected"),
            NodeError::MissingParam { param } => write!(f, "parameter {{{param}}} has no value"),
        }
    }
}

impl NodeError {
    /// The missing file this comes from, where nothing else failed: what a
    /// Fallback replaces
    pub fn get_missing(&self) -> Option<&Path> {
        match self {
            NodeError::Missing { path } | NodeError::Blocked { missing: Some(path), .. } => Some(path),
            _ => None,
        }
    }
}

pub type NodeResult = Result<Arc<Value>, NodeError>;

/// The state of a file a result depends on; a changed stamp means the file
/// was edited, replaced, created or removed
#[derive(Debug, Clone, PartialEq)]
struct FileStamp {
    path: PathBuf,
    modified: Option<SystemTime>,
    len: Option<u64>,
    /// Revision of a layer given in memory instead of the file
    layer_revision: Option<u64>,
}

impl FileStamp {
    fn read(path: PathBuf) -> Self {
        let metadata = std::fs::metadata(&path).ok();
        FileStamp {
            modified: metadata.as_ref().and_then(|metadata| metadata.modified().ok()),
            len: metadata.map(|metadata| metadata.len()),
            path,
            layer_revision: None,
        }
    }
}

/// A layer replacing the contents of its file, such as one being painted
struct LayerOverride {
    revision: u64,
    layer: Arc<Layer>,
}

/// Everything a node's result depends on: while the key stays the same, the
/// cached result is valid
#[derive(PartialEq)]
struct Key {
    op: Op,
    /// Generations of the input results
    inputs: Vec<u64>,
    /// Files read, or why their path could not be formed
    files: Vec<Result<FileStamp, String>>,
    /// Templates filled in with the parameters, which change with them
    texts: Vec<Result<String, String>>,
}

struct Entry {
    key: Key,
    /// Changes whenever the result is recomputed
    generation: u64,
    result: NodeResult,
}

struct LoadedPalette {
    stamps: Vec<FileStamp>,
    palette: Arc<Palette>,
}

/// Evaluates pipelines for one set of parameter values. The pipeline may
/// change between evaluations; results whose node settings, inputs and
/// files are unchanged are reused
pub struct Session {
    base_dir: PathBuf,
    params: HashMap<String, String>,
    palette: Option<LoadedPalette>,
    entries: HashMap<String, Entry>,
    next_generation: u64,
    /// Layers by absolute path, used instead of their files
    layers: HashMap<PathBuf, LayerOverride>,
    next_layer_revision: u64,
}

impl Session {
    /// Paths in pipelines are relative to `base_dir`
    pub fn new(base_dir: &Path) -> Self {
        Session {
            base_dir: base_dir.to_path_buf(),
            params: HashMap::new(),
            palette: None,
            entries: HashMap::new(),
            next_generation: 1,
            layers: HashMap::new(),
            next_layer_revision: 1,
        }
    }

    /// Paths depending on changed parameters are re-read on the next
    /// evaluation
    pub fn set_params(&mut self, params: HashMap<String, String>) {
        self.params = params;
    }

    pub fn get_params(&self) -> &HashMap<String, String> {
        &self.params
    }

    pub fn expand_path(&self, template: &str) -> Result<PathBuf, String> {
        expand_template(template, &self.params).map(|path| self.base_dir.join(path))
    }

    /// Uses `layer` instead of the file at `path` (absolute, as
    /// `expand_path` gives) until `remove_layer`
    pub fn set_layer(&mut self, path: PathBuf, layer: Arc<Layer>) {
        let revision = self.next_layer_revision;
        self.next_layer_revision += 1;
        self.layers.insert(path, LayerOverride { revision, layer });
    }

    /// Goes back to reading the layer at `path` from its file
    pub fn remove_layer(&mut self, path: &Path) {
        self.layers.remove(path);
    }

    pub fn get_palette(&self) -> Option<&Palette> {
        self.palette.as_ref().map(|loaded| loaded.palette.as_ref())
    }

    /// The result of the last evaluation of `node`, if it was evaluated
    pub fn get_result(&self, node: &str) -> Option<&NodeResult> {
        self.entries.get(node).map(|entry| &entry.result)
    }

    /// The text `node` gave in the last evaluation
    pub fn get_text(&self, node: &str) -> Option<&str> {
        match self.get_result(node) {
            Some(Ok(value)) => match value.as_ref() {
                Value::Text(text) => Some(text),
                _ => None,
            },
            _ => None,
        }
    }

    /// The absolute path a text node gives, as a path setting reads it
    pub fn get_text_path(&self, node: &str) -> Result<PathBuf, String> {
        self.get_text(node)
            .map(|text| self.base_dir.join(text))
            .ok_or_else(|| format!("\"{node}\" has no text"))
    }

    /// Evaluates the nodes in `order`, which lists inputs before their
    /// users, and returns the nodes that were recomputed. A failing node
    /// only blocks the nodes depending on it; the whole evaluation fails only
    /// when the palette cannot be loaded
    pub fn evaluate(&mut self, pipeline: &Pipeline, order: &[String]) -> Result<Vec<String>, String> {
        let palette = self
            .update_palette(pipeline)
            .map_err(|problem| format!("palette: {problem}"))?;
        self.entries.retain(|name, _| pipeline.nodes.contains_key(name));
        let mut recomputed = vec![];
        for name in order {
            let op = &pipeline.nodes[name];
            let key = self.create_key(op);
            if self.entries.get(name).is_some_and(|entry| entry.key == key) {
                continue;
            }
            let result = self.compute(&palette, op, &key);
            let generation = self.next_generation;
            self.next_generation += 1;
            self.entries.insert(
                name.clone(),
                Entry {
                    key,
                    generation,
                    result,
                },
            );
            recomputed.push(name.clone());
        }
        Ok(recomputed)
    }

    /// Reloads the palette when its files changed, which invalidates every
    /// result
    fn update_palette(&mut self, pipeline: &Pipeline) -> Result<Arc<Palette>, String> {
        let stamps = [&pipeline.palette.image, &pipeline.palette.ranges]
            .iter()
            .map(|template| self.expand_path(template).map(FileStamp::read))
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(loaded) = &self.palette
            && loaded.stamps == stamps
        {
            return Ok(Arc::clone(&loaded.palette));
        }
        self.palette = None;
        self.entries.clear();
        let palette = Arc::new(load_palette(&stamps[0].path, &stamps[1].path)?);
        self.palette = Some(LoadedPalette {
            stamps,
            palette: Arc::clone(&palette),
        });
        Ok(palette)
    }

    fn create_key(&self, op: &Op) -> Key {
        Key {
            op: op.clone(),
            inputs: op
                .get_inputs()
                .iter()
                // 0 is never a generation: a missing input never matches
                .map(|(input, _)| self.entries.get(*input).map_or(0, |entry| entry.generation))
                .collect(),
            files: op
                .get_files()
                .into_iter()
                .map(|file| {
                    let path = match file {
                        FileSource::Template(template) => self.expand_path(template),
                        FileSource::Node(node) => self.get_text_path(node),
                    };
                    path.map(|path| match self.layers.get(&path) {
                        Some(layer) => FileStamp {
                            path,
                            modified: None,
                            len: None,
                            layer_revision: Some(layer.revision),
                        },
                        None => FileStamp::read(path),
                    })
                })
                .collect(),
            texts: op
                .get_active_templates()
                .into_iter()
                .map(|template| expand_template(template, &self.params))
                .collect(),
        }
    }

    fn compute(&self, palette: &Palette, op: &Op, key: &Key) -> NodeResult {
        if let Some(slot) = op
            .get_input_slots()
            .into_iter()
            .find(|slot| !slot.optional && slot.node.is_none())
        {
            return Err(NodeError::Unconnected { field: slot.field.to_string() });
        }
        let missing = op
            .get_active_templates()
            .into_iter()
            .filter_map(|template| get_template_keys(template).ok())
            .flatten()
            .find(|key| {
                let base = key.strip_suffix("_stem").unwrap_or(key);
                !self.params.contains_key(*key) && !self.params.contains_key(base)
            });
        if let Some(key) = missing {
            let param = key.strip_suffix("_stem").unwrap_or(key);
            return Err(NodeError::MissingParam {
                param: param.to_string(),
            });
        }
        let blocked_by = |input: &str, error: Option<&NodeError>| NodeError::Blocked {
            input: input.to_string(),
            missing: error.and_then(NodeError::get_missing).map(Path::to_path_buf),
        };
        if let Op::Fallback { input, otherwise, .. } = op {
            let chosen = match self.get_result(input) {
                Some(Ok(value)) => return Ok(Arc::clone(value)),
                Some(Err(error)) if error.get_missing().is_some() => otherwise,
                other => return Err(blocked_by(input, other.and_then(|result| result.as_ref().err()))),
            };
            return match self.get_result(chosen) {
                Some(Ok(value)) => Ok(Arc::clone(value)),
                other => Err(blocked_by(chosen, other.and_then(|result| result.as_ref().err()))),
            };
        }
        let mut inputs = HashMap::new();
        // A missing file blocks the node only where nothing else failed, so
        // that a Fallback never hides another problem
        let mut blocked: Option<NodeError> = None;
        for (input, _) in op.get_inputs() {
            match self.get_result(input) {
                Some(Ok(value)) => {
                    inputs.insert(input, Arc::clone(value));
                }
                other => {
                    let error = blocked_by(input, other.and_then(|result| result.as_ref().err()));
                    match (&blocked, error.get_missing()) {
                        (_, None) => return Err(error),
                        (None, Some(_)) => blocked = Some(error),
                        (Some(_), Some(_)) => (),
                    }
                }
            }
        }
        if let Some(error) = blocked {
            return Err(error);
        }
        let files = key
            .files
            .iter()
            .map(|file| file.as_ref().map(|stamp| stamp.path.as_path()).map_err(Clone::clone))
            .collect::<Result<Vec<_>, _>>()
            .map_err(NodeError::Failed)?;
        if op.needs_files()
            && let Some(path) = files.iter().find(|path| !path.exists() && !self.layers.contains_key(**path))
        {
            return Err(NodeError::Missing { path: path.to_path_buf() });
        }
        let get_layer = |path: &Path| -> Result<Option<Layer>, String> {
            match self.layers.get(path) {
                Some(layer) => Ok(Some(layer.layer.as_ref().clone())),
                None if path.exists() => Layer::load(path).map(Some),
                None => Ok(None),
            }
        };
        // Settings reading number nodes take their numbers
        let get_number = |node: &str| match inputs.get(node).map(|value| value.as_ref()) {
            Some(Value::Number(number)) => Some(*number),
            _ => None,
        };
        let op = op.resolve_numbers(&get_number).map_err(NodeError::Failed)?;
        // Text settings take their templates filled in, or their nodes' text
        let get_text = |node: &str| match inputs.get(node).map(|value| value.as_ref()) {
            Some(Value::Text(text)) => Some(text.clone()),
            _ => None,
        };
        let op = op
            .resolve_texts(&|template| expand_template(template, &self.params), &get_text)
            .map_err(NodeError::Failed)?;
        evaluate_op(palette, &op, &inputs, &files, &get_layer)
            .map(Arc::new)
            .map_err(NodeError::Failed)
    }

    /// Saves the result of `node`, masks as grayscale, creating missing
    /// directories
    pub fn save_node(&self, node: &str, path: &Path, format: ImageFormat) -> Result<(), String> {
        let value = match self.get_result(node) {
            Some(Ok(value)) => value,
            Some(Err(error)) => return Err(format!("node \"{node}\": {error}")),
            None => return Err(format!("node \"{node}\" was not evaluated")),
        };
        let palette = self.get_palette().ok_or("no palette is loaded")?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
        }
        match value.as_ref() {
            Value::Image(image) => palette.save_image_as(image, path, format).map(|_| ()),
            Value::Mask(mask) => mask.save(path),
            Value::Number(number) => return Err(format!("node \"{node}\" is the number {number}, not an image to write")),
            Value::Text(text) => return Err(format!("node \"{node}\" is the text \"{text}\", not an image to write")),
        }
        .map_err(|error| error.to_string())
    }

    /// Saves every output of `pipeline`, returning the paths written
    pub fn write_outputs(&self, pipeline: &Pipeline) -> Result<Vec<PathBuf>, String> {
        pipeline
            .outputs
            .iter()
            .map(|(node, output)| {
                let path = match output.get_path_node() {
                    Some(path_node) => self.get_text_path(path_node),
                    None => self.expand_path(output.get_path()),
                }
                .map_err(|problem| format!("output of \"{node}\": {problem}"))?;
                self.save_node(node, &path, output.get_format())
                    .map_err(|problem| format!("output of \"{node}\": {problem}"))?;
                Ok(path)
            })
            .collect()
    }
}

impl Pipeline {
    /// Problems with parameter values: undeclared parameters and, with
    /// `require_all`, declared parameters without a value
    pub fn check_params(&self, params: &HashMap<String, String>, require_all: bool) -> Vec<String> {
        let mut problems = vec![];
        if require_all {
            self.params
                .keys()
                .filter(|param| !params.contains_key(*param))
                .for_each(|param| problems.push(format!("parameter \"{param}\" is not set")));
        }
        params
            .keys()
            .filter(|param| !self.params.contains_key(*param))
            .for_each(|param| problems.push(format!("parameter \"{param}\" is not declared")));
        problems
    }

    /// Loads the palette and resolves range names and maps without
    /// processing images. Maps whose path uses a parameter without a value
    /// are skipped
    pub fn check_resources(&self, base_dir: &Path, params: &HashMap<String, String>) -> Vec<String> {
        let resolve =
            |template: &str| expand_template(template, params).map(|path| base_dir.join(path));
        let palette = match resolve(&self.palette.image)
            .and_then(|image| load_palette(&image, &resolve(&self.palette.ranges)?))
        {
            Ok(palette) => palette,
            Err(problem) => return vec![format!("palette: {problem}")],
        };
        let mut problems = vec![];
        for (name, op) in &self.nodes {
            let found = match op {
                Op::Gradient { range, .. } => {
                    resolve_range(&palette, range).err().into_iter().collect()
                }
                Op::RangeMask { ranges, .. } => resolve_ranges(&palette, ranges).err().unwrap_or_default(),
                Op::Remap {
                    map: MapSource::File(map),
                    ..
                } => match resolve(map) {
                    Ok(path) => load_mapping(&palette, &path).err().into_iter().collect(),
                    Err(_) => continue,
                },
                Op::Remap {
                    map: MapSource::Pairs(pairs),
                    ..
                } => create_mapping(&palette, pairs).err().into_iter().collect(),
                _ => vec![],
            };
            problems.extend(found.into_iter().map(|problem| format!("node \"{name}\": {problem}")));
        }
        problems
    }
}

fn load_palette(image: &Path, ranges: &Path) -> Result<Palette, String> {
    let image = LoadedImage::load(image).map_err(|error| error.to_string())?;
    Palette::new(image, ranges).map_err(|error| error.to_string())
}

fn load_mapping(palette: &Palette, path: &Path) -> Result<PaletteMapping, String> {
    PaletteMapping::load_within(path, palette.get_range_set()).map_err(|error| error.to_string())
}

fn create_mapping(palette: &Palette, pairs: &[(String, String)]) -> Result<PaletteMapping, String> {
    PaletteMapping::create_within(pairs, palette.get_range_set()).map_err(|error| error.to_string())
}

fn resolve_range(palette: &Palette, name: &str) -> Result<RangeId, String> {
    palette
        .get_range_id(&PaletteRangeName::from(name))
        .map_err(|error| error.to_string())
}

/// All ranges, or every problem found
fn resolve_ranges(palette: &Palette, names: &[String]) -> Result<Vec<RangeId>, Vec<String>> {
    let (found, problems): (Vec<_>, Vec<_>) = names
        .iter()
        .map(|name| resolve_range(palette, name))
        .partition(Result::is_ok);
    match problems.is_empty() {
        true => Ok(found.into_iter().map(Result::unwrap).collect()),
        false => Err(problems.into_iter().map(Result::unwrap_err).collect()),
    }
}

/// Computes one node from its input values and the resolved paths of the
/// files it reads (see `Op::get_file_templates`); `get_layer` gives a
/// painted layer, None when it does not exist yet
fn evaluate_op(
    palette: &Palette,
    op: &Op,
    inputs: &HashMap<&str, Arc<Value>>,
    files: &[&Path],
    get_layer: &dyn Fn(&Path) -> Result<Option<Layer>, String>,
) -> Result<Value, String> {
    let get_image = |node: &str| match inputs[node].as_ref() {
        Value::Image(image) => image,
        _ => unreachable!("kinds are checked before evaluation"),
    };
    let get_text = |node: &str| match inputs[node].as_ref() {
        Value::Text(text) => text.as_str(),
        _ => unreachable!("kinds are checked before evaluation"),
    };
    let get_mask = |node: &str| match inputs[node].as_ref() {
        Value::Mask(mask) => mask,
        _ => unreachable!("kinds are checked before evaluation"),
    };
    let shift_lightness = |input: &str, op: LightnessOp, amounts: Amounts| {
        palette
            .apply_lightness(get_image(input), op, &amounts, RangeSelector::Own)
            .map(Value::Image)
            .map_err(|error| error.to_string())
    };
    let get_amounts = |input: &str, amount: &Amount| match amount {
        Amount::Constant(amount) => Ok(Amounts::Constant(amount.get())),
        Amount::From { from, .. } if from.get_node().is_empty() => {
            Err("input \"amount\" is not connected".to_string())
        }
        Amount::From { from, scale } => {
            let image = get_image(input);
            Ok(Amounts::create_from_image(
                get_image(from.get_node()),
                image.get_width(),
                image.get_height(),
                from.get_placement(),
                scale.get(),
            ))
        }
    };
    let place_mask = |mask: &Input, width: usize, height: usize| {
        get_mask(mask.get_node()).place(width, height, mask.get_placement())
    };
    let check_size = |width: usize, height: usize| match width > 0 && height > 0 {
        true => Ok(()),
        false => Err(format!("size {width}x{height} must be at least 1x1")),
    };
    let wrap_error = |error: PaletteError| error.to_string();

    Ok(match op {
        // Both are replaced by the nodes they stand for before evaluation
        Op::Input { .. } => return Err("Input nodes belong in group files".to_string()),
        Op::Group { path, .. } => return Err(format!("group {path} was not expanded")),
        Op::Load { .. } => {
            Value::Image(palette.quantise_image(&LoadedImage::load(files[0]).map_err(wrap_error)?))
        }
        Op::Paint {
            kind,
            reference,
            width,
            height,
            ..
        } => {
            let (width, height) = match reference.as_deref().filter(|node| !node.is_empty()) {
                Some(node) => {
                    let image = get_image(node);
                    (image.get_width(), image.get_height())
                }
                None => (width.get(), height.get()),
            };
            check_size(width, height)?;
            let layer = get_layer(files[0])?
                .map(|layer| layer.create_resized(width, height))
                .unwrap_or_else(|| Layer::create_empty(width, height));
            match kind {
                PaintKind::Image => {
                    let indices: Vec<Option<PaletteIndex>> = layer
                        .get_values()
                        .iter()
                        .map(|value| value.map(|index| PaletteIndex::from(index as usize)))
                        .collect();
                    Value::Image(palette.create_indexed_image(width, height, &indices).map_err(wrap_error)?)
                }
                PaintKind::Mask => Value::Mask(
                    Mask::create_from_values(width, height, layer.get_values().iter().map(Option::is_some).collect())
                        .map_err(wrap_error)?,
                ),
            }
        }
        Op::Fill {
            width,
            height,
            index,
        } => {
            let (width, height) = (width.get(), height.get());
            check_size(width, height)?;
            Value::Image(match index {
                Some(index) => palette.create_filled_image(width, height, PaletteIndex::from(index.get())),
                None => palette.create_indexed_image(width, height, &vec![None; width * height]),
            }
            .map_err(wrap_error)?)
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
            let (width, height, from, to) = (width.get(), height.get(), from.get(), to.get());
            check_size(width, height)?;
            let range = resolve_range(palette, range)?;
            let get_progress = |position: usize, length: usize| match length {
                1 => 0f32,
                _ => position as f32 / (length - 1) as f32,
            };
            Value::Image(palette.create_lightness_image(width, height, range, |x, y| {
                let progress = match direction {
                    Direction::Horizontal => get_progress(x, width),
                    Direction::Vertical => get_progress(y, height),
                };
                (from + (to - from) * falloff.apply(progress)) * 100f32
            }))
        }
        Op::Remap { input, map } => {
            let mapping = match map {
                MapSource::File(_) => load_mapping(palette, files[0])?,
                MapSource::Pairs(pairs) => create_mapping(palette, pairs)?,
            };
            Value::Image(palette.remap_image(get_image(input), &mapping))
        }
        Op::RemapBy { input, by } => Value::Image(palette.remap_image_by(
            get_image(input),
            get_image(by.get_node()),
            by.get_placement(),
        )),
        Op::Darken { input, amount } => {
            shift_lightness(input, LightnessOp::Darken, get_amounts(input, amount)?)?
        }
        Op::Brighten { input, amount } => {
            shift_lightness(input, LightnessOp::Brighten, get_amounts(input, amount)?)?
        }
        Op::Contrast {
            input,
            amount,
            pivot,
        } => shift_lightness(
            input,
            LightnessOp::Contrast {
                pivot: pivot.as_ref().map(|pivot| pivot.get() * 100f32),
            },
            get_amounts(input, amount)?,
        )?,
        Op::Multiply {
            input,
            by,
            strength,
        } => {
            // Factor 1 − s · (1 − L_by/100): reading `by` with scale s
            // gives s · L_by/100, so 1 − s is added
            let strength = strength.get();
            let amounts = match get_amounts(
                input,
                &Amount::From {
                    from: by.clone(),
                    scale: Num::Value(strength),
                },
            )? {
                Amounts::PerPixel {
                    width,
                    height,
                    values,
                } => Amounts::PerPixel {
                    width,
                    height,
                    values: values
                        .into_iter()
                        .map(|value| value.map(|value| value + 1f32 - strength))
                        .collect(),
                },
                constant => constant,
            };
            shift_lightness(input, LightnessOp::Multiply, amounts)?
        }
        Op::Noise { input, amount, seed } => {
            // Per pixel: amount · (noise − ½), added to the lightness
            let image = get_image(input);
            let (width, height) = (image.get_width(), image.get_height());
            let amounts = get_amounts(input, amount)?;
            let values = image
                .get_pixels()
                .iter()
                .enumerate()
                .map(|(position, pixel)| {
                    let amount = match &amounts {
                        Amounts::Constant(amount) => Some(*amount),
                        Amounts::PerPixel { values, .. } => values[position],
                    };
                    let noise = get_noise(position % width, position / width, pixel.get_index().get_position(), seed.get());
                    amount.map(|amount| amount * (noise - 0.5))
                })
                .collect();
            shift_lightness(
                input,
                LightnessOp::Add,
                Amounts::PerPixel {
                    width,
                    height,
                    values,
                },
            )?
        }
        Op::Invert { input } => shift_lightness(input, LightnessOp::Invert, Amounts::Constant(0f32))?,
        Op::StepMask { input, lightness } => Value::Mask(get_image(input).make_mask(MaskType::Step {
            lightness: lightness.get(),
        })),
        Op::RangeMask { input, ranges } => {
            let ranges = resolve_ranges(palette, ranges).map_err(|problems| problems.join("; "))?;
            Value::Mask(get_image(input).make_range_mask(&ranges))
        }
        Op::Dither {
            input,
            pattern,
            offset,
        } => Value::Mask(create_dither_mask(get_image(input), *pattern, (offset.0.get(), offset.1.get()))),
        Op::AlphaMask { input } => Value::Mask(get_image(input).make_alpha_mask()),
        Op::SetAlpha { input, mask } => {
            let image = get_image(input);
            let mask = place_mask(mask, image.get_width(), image.get_height());
            Value::Image(image.clone().apply_alpha_mask(&mask).map_err(wrap_error)?)
        }
        Op::Not { input } => Value::Mask(get_mask(input).clone().invert()),
        Op::And { input, with } => Value::Mask(
            get_mask(input)
                .clone()
                .intersect(get_mask(with.get_node()), with.get_placement()),
        ),
        Op::Or { input, with } => Value::Mask(
            get_mask(input)
                .clone()
                .unite(get_mask(with.get_node()), with.get_placement()),
        ),
        Op::Combine { base, over, mask } => {
            let base = get_image(base);
            let (width, height) = (base.get_width(), base.get_height());
            // A mask input that is not connected means no mask
            let mask = match mask.as_ref().filter(|mask| !mask.get_node().is_empty()) {
                Some(mask) => place_mask(mask, width, height),
                None => Mask::create_filled(width, height, true),
            };
            Value::Image(
                base.clone()
                    .combine_at(get_image(over.get_node()), over.get_placement(), &mask)
                    .map_err(wrap_error)?,
            )
        }
        Op::Scale { input, x, y } => {
            let x = x.get();
            Value::Image(get_image(input).scale(x, y.as_ref().map_or(x, Num::get)))
        }
        Op::Crop {
            input,
            x,
            y,
            width,
            height,
            wrap,
        } => {
            let image = get_image(input);
            let (x, y, width, height) = (x.get(), y.get(), width.get(), height.get());
            Value::Image(match (*wrap, usize::try_from(x), usize::try_from(y)) {
                // The image tiled so that (x, y) lands on the corner
                (true, _, _) => image.tile(width, height, -x, -y),
                (false, Ok(x), Ok(y)) if x + width <= image.get_width() && y + height <= image.get_height() => {
                    image.crop(x, y, width, height)
                }
                (false, _, _) => {
                    return Err(format!(
                        "the region {x}, {y} to {}, {} lies outside the {}x{} image; wrap lets it continue across the edges",
                        x + width as i64,
                        y + height as i64,
                        image.get_width(),
                        image.get_height()
                    ));
                }
            }
            .map_err(wrap_error)?)
        }
        Op::Tile {
            input,
            width,
            height,
            at,
        } => Value::Image(
            get_image(input)
                .tile(width.get(), height.get(), at.0.get(), at.1.get())
                .map_err(wrap_error)?,
        ),
        Op::Mirror { input, axis } => Value::Image(get_image(input).mirror((*axis).into())),
        Op::Rotate {
            input,
            quarter_turns,
        } => Value::Image(get_image(input).rotate(quarter_turns.get())),
        Op::Fallback { .. } => unreachable!("fallbacks pass on their inputs' values"),
        Op::Number { value } => Value::Number(*value),
        Op::Math { op, a, b } => Value::Number(op.apply(a.get(), b.get())?),
        Op::Round { input, mode } => match inputs[input.as_str()].as_ref() {
            Value::Number(number) => Value::Number(mode.apply(*number)),
            _ => unreachable!("kinds are checked before evaluation"),
        },
        Op::Size { input, axis } => {
            let image = get_image(input);
            Value::Number(match axis {
                SizeAxis::Width => image.get_width(),
                SizeAxis::Height => image.get_height(),
            } as f64)
        }
        // Templates and text settings were filled in before
        Op::Text { value } => Value::Text(value.clone()),
        Op::Join { first, second } => Value::Text(format!("{}{}", first.get_template(), second.get_template())),
        Op::PathPart { input, part } => Value::Text(part.apply(get_text(input))),
        Op::Slice { input, start, end } => {
            Value::Text(slice_text(get_text(input), start.get(), end.as_ref().map(Num::get)))
        }
        Op::Split { input, separator, index } => {
            Value::Text(split_text(get_text(input), separator.get_template(), index.get())?)
        }
        Op::Replace { input, from, to } => {
            Value::Text(replace_text(get_text(input), from.get_template(), to.get_template())?)
        }
        Op::Format { input, digits } => match inputs[input.as_str()].as_ref() {
            Value::Number(number) => Value::Text(format_number(*number, digits.get())?),
            _ => unreachable!("kinds are checked before evaluation"),
        },
        Op::Parse { input } => Value::Number(parse_number(get_text(input))?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::File;
    use std::time::Duration;

    /// A directory with an 8-color palette (ranges Gray and Red) and a 4x4
    /// gray texture
    fn create_fixture(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("flow-session-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let colors: [[u8; 3]; 8] = [
            [0, 0, 0],
            [85, 85, 85],
            [170, 170, 170],
            [255, 255, 255],
            [64, 0, 0],
            [128, 0, 0],
            [192, 0, 0],
            [255, 0, 0],
        ];
        image::RgbImage::from_fn(8, 1, |x, _| image::Rgb(colors[x as usize]))
            .save(dir.join("palette.png"))
            .unwrap();
        std::fs::write(
            dir.join("test.ranges"),
            r#"[(name: "Gray", colors: [[0, 3]]), (name: "Red", colors: [[4, 7]])]"#,
        )
        .unwrap();
        image::RgbImage::from_fn(4, 4, |x, y| {
            let value = (x * 4 + y) as u8 * 16;
            image::Rgb([value, value, value])
        })
        .save(dir.join("texture.png"))
        .unwrap();
        dir
    }

    fn parse(nodes: &str) -> Pipeline {
        Pipeline::parse(&format!(
            r#"Pipeline(
                palette: (image: "palette.png", ranges: "test.ranges"),
                params: ["input"],
                nodes: {{ {nodes} }},
                outputs: {{}},
            )"#
        ))
        .unwrap()
    }

    const NODES: &str = r#"
        "src": Load(path: "{input}"),
        "dark": Darken(input: "src", amount: 0.5),
        "lit": Brighten(input: "src", amount: 0.2),
        "both": Multiply(input: "dark", by: "lit"),
    "#;

    /// Evaluates every node, returning the recomputed ones sorted
    fn evaluate(session: &mut Session, pipeline: &Pipeline) -> Vec<String> {
        let nodes: Vec<String> = pipeline.nodes.keys().cloned().collect();
        let order = pipeline.check_structure(&nodes).map(|structure| structure.order);
        let mut recomputed = session.evaluate(pipeline, &order.unwrap()).unwrap();
        recomputed.sort();
        recomputed
    }

    fn create_session(dir: &Path, input: &str) -> Session {
        let mut session = Session::new(dir);
        session.set_params(HashMap::from([("input".to_string(), input.to_string())]));
        session
    }

    fn touch(path: &Path, seconds: u64) {
        File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(seconds))
            .unwrap();
    }

    #[test]
    fn reuses_unchanged_results() {
        let dir = create_fixture("reuse");
        let pipeline = parse(NODES);
        let mut session = create_session(&dir, "texture.png");
        assert_eq!(evaluate(&mut session, &pipeline), ["both", "dark", "lit", "src"]);
        assert!(evaluate(&mut session, &pipeline).is_empty());
    }

    #[test]
    fn recomputes_only_downstream_of_an_edit() {
        let dir = create_fixture("edit");
        let mut session = create_session(&dir, "texture.png");
        evaluate(&mut session, &parse(NODES));
        let edited = parse(&NODES.replace("amount: 0.5", "amount: 0.3"));
        assert_eq!(evaluate(&mut session, &edited), ["both", "dark"]);

        let removed = parse(r#""src": Load(path: "{input}"), "lit": Brighten(input: "src", amount: 0.2),"#);
        assert!(evaluate(&mut session, &removed).is_empty());
        assert!(session.get_result("dark").is_none());
    }

    #[test]
    fn recomputes_after_files_or_params_change() {
        let dir = create_fixture("files");
        let pipeline = parse(NODES);
        let mut session = create_session(&dir, "texture.png");
        evaluate(&mut session, &pipeline);

        touch(&dir.join("texture.png"), 1_000);
        assert_eq!(evaluate(&mut session, &pipeline), ["both", "dark", "lit", "src"]);

        std::fs::copy(dir.join("texture.png"), dir.join("other.png")).unwrap();
        session.set_params(HashMap::from([("input".to_string(), "other.png".to_string())]));
        assert_eq!(evaluate(&mut session, &pipeline), ["both", "dark", "lit", "src"]);

        // The palette affects every result
        touch(&dir.join("palette.png"), 2_000);
        assert_eq!(evaluate(&mut session, &pipeline), ["both", "dark", "lit", "src"]);
    }

    #[test]
    fn remaps_with_pairs_written_in_the_node() {
        let dir = create_fixture("pairs");
        let pipeline = parse(
            r#"
            "src": Load(path: "{input}"),
            "red": Remap(input: "src", map: [("Gray", "Red")]),
            "bad": Remap(input: "src", map: [("Gray", "Nope")]),
            "#,
        );
        let mut session = create_session(&dir, "texture.png");
        evaluate(&mut session, &pipeline);
        let Some(Ok(value)) = session.get_result("red") else {
            panic!("remap failed")
        };
        let Value::Image(image) = value.as_ref() else {
            panic!()
        };
        // Red is indices 4 to 7
        assert!(image.get_indices().iter().all(|index| (4..8).contains(&index.get_position())));
        assert!(matches!(session.get_result("bad"), Some(Err(NodeError::Failed(problem))) if problem.contains("Nope")));
        assert!(pipeline.check_resources(&dir, session.get_params()).iter().any(|problem| problem.contains("Nope")));
    }

    #[test]
    fn contrast_pivots_on_the_range_middle_or_a_given_lightness() {
        let dir = create_fixture("contrast");
        let pipeline = parse(
            r#"
            "src": Load(path: "{input}"),
            "flat": Contrast(input: "src", amount: -1.0),
            "flat_low": Contrast(input: "src", amount: -1.0, pivot: 0.2),
            "same": Contrast(input: "src", amount: 0.0),
            "#,
        );
        let mut session = create_session(&dir, "texture.png");
        evaluate(&mut session, &pipeline);
        let get_lightness = |node: &str| -> Vec<f32> {
            let Some(Ok(value)) = session.get_result(node) else {
                panic!("{node} failed")
            };
            let Value::Image(image) = value.as_ref() else {
                panic!()
            };
            image.get_pixels().iter().map(|pixel| pixel.get_real_lightness()).collect()
        };
        assert_eq!(get_lightness("same"), get_lightness("src"));
        // Flattening leaves every pixel at the middle of its own range: dark
        // grays the fixture quantises into Red get Red's middle
        let Some(Ok(source)) = session.get_result("src") else {
            panic!()
        };
        let Value::Image(source) = source.as_ref() else {
            panic!()
        };
        let mut middles: HashMap<String, f32> = HashMap::new();
        for (pixel, flat) in source.get_pixels().iter().zip(get_lightness("flat")) {
            let range = format!("{:?}", pixel.get_range());
            let middle = *middles.entry(range).or_insert(flat);
            assert!((flat - middle).abs() < 1e-4, "{flat} vs {middle}");
        }
        assert_eq!(middles.len(), 2, "both ranges occur");
        assert!(get_lightness("flat_low").iter().all(|lightness| (lightness - 20f32).abs() < 1e-4));
    }

    #[test]
    fn paths_with_unset_parameters_wait_for_a_value() {
        let dir = create_fixture("unset");
        let pipeline = parse(r#""src": Load(path: "{input}"), "after": Invert(input: "src"),"#);
        let mut session = Session::new(&dir);
        evaluate(&mut session, &pipeline);
        assert_eq!(
            session.get_result("src").unwrap().as_ref().err(),
            Some(&NodeError::MissingParam { param: "input".to_string() })
        );
        assert!(matches!(session.get_result("after"), Some(Err(NodeError::Blocked { .. }))));
        session.set_params(HashMap::from([("input".to_string(), "texture.png".to_string())]));
        evaluate(&mut session, &pipeline);
        assert!(matches!(session.get_result("after"), Some(Ok(_))));
    }

    #[test]
    fn painted_layers_drive_other_nodes() {
        let dir = create_fixture("paint");
        let mut layer = Layer::create_empty(4, 4);
        // Index 6 is in Red
        layer.set(1, 1, Some(6));
        layer.set(2, 1, Some(6));
        layer.save(&dir.join("paint/colors.png")).unwrap();
        let mut mask = Layer::create_empty(2, 2);
        mask.set(0, 0, Some(255));
        mask.save(&dir.join("paint/mask.png")).unwrap();
        let pipeline = parse(
            r#"
            "src": Load(path: "{input}"),
            "colors": Paint(path: "paint/colors.png", reference: "src", width: 1, height: 1),
            "mask": Paint(path: "paint/mask.png", kind: Mask, width: 2, height: 2),
            "nothing": Paint(path: "paint/missing.png", width: 3, height: 2),
            "covered": Combine(base: "src", over: "colors"),
            "darkened": Darken(input: "src", amount: (from: "colors", scale: 10.0)),
            "#,
        );
        let mut session = create_session(&dir, "texture.png");
        evaluate(&mut session, &pipeline);
        let get_image = |session: &Session, node: &str| -> IndexedImage {
            match session.get_result(node) {
                Some(Ok(value)) => match value.as_ref() {
                    Value::Image(image) => image.clone(),
                    _ => panic!("{node} is not an image"),
                },
                other => panic!("{node}: {:?}", other.map(|result| result.as_ref().err())),
            }
        };
        let source = get_image(&session, "src");
        let colors = get_image(&session, "colors");
        // The reference sets the size; indices are exact
        assert_eq!((colors.get_width(), colors.get_height()), (4, 4));
        assert_eq!(colors.get_pixels()[5].get_index().get_position(), 6);
        assert_eq!(colors.get_pixels()[0].get_alpha(), 0f32);
        // Unpainted pixels have no effect
        let covered = get_image(&session, "covered");
        let darkened = get_image(&session, "darkened");
        for position in 0..16 {
            let painted = position == 5 || position == 6;
            let index = |image: &IndexedImage| image.get_pixels()[position].get_index().get_position();
            assert_eq!(index(&covered) == 6, painted || index(&source) == 6, "covered {position}");
            let lightness = |image: &IndexedImage| image.get_pixels()[position].get_real_lightness();
            assert_eq!(lightness(&darkened) == lightness(&source), !painted || lightness(&source) == 0f32, "darkened {position}");
        }
        let Some(Ok(value)) = session.get_result("mask") else {
            panic!()
        };
        let Value::Mask(mask) = value.as_ref() else { panic!() };
        assert_eq!(mask.get_values(), [true, false, false, false]);
        assert!(get_image(&session, "nothing").get_pixels().iter().all(|pixel| pixel.get_alpha() == 0f32));

        // A layer in memory replaces the file and recomputes what reads it
        let mut painted = layer.clone();
        painted.set(0, 0, Some(1));
        let path = session.expand_path("paint/colors.png").unwrap();
        session.set_layer(path.clone(), Arc::new(painted));
        assert_eq!(evaluate(&mut session, &pipeline), ["colors", "covered", "darkened"]);
        assert_eq!(get_image(&session, "colors").get_pixels()[0].get_index().get_position(), 1);
        assert!(evaluate(&mut session, &pipeline).is_empty());
        session.remove_layer(&path);
        assert_eq!(evaluate(&mut session, &pipeline), ["colors", "covered", "darkened"]);
    }

    #[test]
    fn unconnected_inputs_fail_only_their_node() {
        let dir = create_fixture("unconnected");
        let pipeline = parse(
            r#"
            "src": Load(path: "{input}"),
            "lonely": Invert(input: ""),
            "after": Invert(input: "lonely"),
            "maskless": Combine(base: "src", over: "src", mask: ""),
            "no_amount": Darken(input: "src", amount: (from: "")),
            "#,
        );
        let mut session = create_session(&dir, "texture.png");
        evaluate(&mut session, &pipeline);
        assert_eq!(
            session.get_result("lonely").unwrap().as_ref().err(),
            Some(&NodeError::Unconnected { field: "input".to_string() })
        );
        assert!(matches!(session.get_result("after"), Some(Err(NodeError::Blocked { .. }))));
        assert!(matches!(session.get_result("maskless"), Some(Ok(_))));
        assert!(matches!(session.get_result("no_amount"), Some(Err(NodeError::Failed(problem))) if problem.contains("amount")));
    }

    #[test]
    fn failures_block_only_dependent_nodes() {
        let dir = create_fixture("failure");
        let pipeline = parse(
            r#"
            "src": Load(path: "{input}"),
            "bad": RangeMask(input: "src", ranges: ["Red", "Blue"]),
            "inverse": Not(input: "bad"),
            "fine": RangeMask(input: "src", ranges: ["Gray"]),
            "#,
        );
        let mut session = create_session(&dir, "texture.png");
        evaluate(&mut session, &pipeline);
        assert!(matches!(session.get_result("bad"), Some(Err(NodeError::Failed(_)))));
        assert_eq!(
            session.get_result("inverse").unwrap().as_ref().err(),
            Some(&NodeError::Blocked { input: "bad".to_string(), missing: None })
        );
        assert!(matches!(session.get_result("fine"), Some(Ok(_))));

        // A missing file fails its node, and the node recovers once the
        // file exists
        let mut session = create_session(&dir, "later.png");
        evaluate(&mut session, &pipeline);
        assert!(matches!(session.get_result("src"), Some(Err(NodeError::Missing { .. }))));
        std::fs::copy(dir.join("texture.png"), dir.join("later.png")).unwrap();
        evaluate(&mut session, &pipeline);
        assert!(matches!(session.get_result("fine"), Some(Ok(_))));
    }

    #[test]
    fn text_nodes_build_paths_and_fallbacks_replace_missing_files() {
        let dir = create_fixture("text");
        std::fs::create_dir_all(dir.join("masks")).unwrap();
        image::RgbaImage::from_fn(4, 4, |x, _| image::Rgba([255, 255, 255, if x < 2 { 255 } else { 0 }]))
            .save(dir.join("masks/mask01.png"))
            .unwrap();
        let pipeline = Pipeline::parse(
            r#"Pipeline(
                palette: (image: "palette.png", ranges: "test.ranges"),
                params: ["input", "masks"],
                nodes: {
                    "src": Load(path: "{input}"),
                    "name": Text(value: "{input_stem}"),
                    "number": Slice(input: "name", start: -2),
                    "folder": Join(first: "{masks}/mask", second: (node: "number")),
                    "path": Join(first: (node: "folder"), second: ".png"),
                    "mask_image": Load(path: (node: "path")),
                    "empty": Fill(width: 4, height: 4),
                    "mask_or_empty": Fallback(kind: Image, input: "mask_image", otherwise: "empty"),
                    "mask": AlphaMask(input: "mask_or_empty"),
                    "red": Fill(width: 4, height: 4, index: 6),
                    "result": Combine(base: "src", over: "red", mask: "mask"),
                    "piece": Split(input: "name", separator: "x", index: -1),
                    "renamed": Replace(input: "name", from: "tex", to: "out"),
                    "ext": PathPart(input: "path", part: Extension),
                    "broken": Fallback(kind: Image, input: "bad", otherwise: "empty"),
                    "bad": Remap(input: "src", map: [("Gray", "Nope")]),
                    "parsed": Parse(input: "number"),
                    "later": Math(op: Add, a: "parsed", b: 10),
                    "padded": Format(input: "later", digits: 3),
                    "not_a_number": Parse(input: "name"),
                },
                outputs: {},
            )"#,
        )
        .unwrap();
        std::fs::copy(dir.join("texture.png"), dir.join("tex01.png")).unwrap();
        std::fs::copy(dir.join("texture.png"), dir.join("tex02.png")).unwrap();
        let mut session = Session::new(&dir);
        let set_input = |session: &mut Session, input: &str| {
            session.set_params(HashMap::from([
                ("input".to_string(), input.to_string()),
                ("masks".to_string(), "masks".to_string()),
            ]))
        };
        set_input(&mut session, "tex01.png");
        evaluate(&mut session, &pipeline);
        assert_eq!(session.get_text("path"), Some("masks/mask01.png"));
        assert_eq!(session.get_text("piece"), Some("01"));
        assert_eq!(session.get_text("renamed"), Some("out01"));
        assert_eq!(session.get_text("ext"), Some("png"));
        assert_eq!(session.get_text("padded"), Some("011"));
        assert!(matches!(session.get_result("not_a_number"), Some(Err(NodeError::Failed(_)))));
        let get_indices = |session: &Session| match session.get_result("result") {
            Some(Ok(value)) => match value.as_ref() {
                Value::Image(image) => image.get_indices().iter().map(|index| index.get_position()).collect::<Vec<_>>(),
                _ => panic!(),
            },
            other => panic!("{:?}", other.map(|result| result.as_ref().err())),
        };
        // Red where the mask is opaque: the first two columns
        let indices = get_indices(&session);
        assert!(indices.iter().enumerate().filter(|(position, _)| position % 4 < 2).all(|(_, index)| *index == 6));
        // A fallback passes on other failures
        assert!(matches!(
            session.get_result("broken"),
            Some(Err(NodeError::Blocked { input, missing: None })) if input == "bad"
        ));

        // No mask02: the fallback gives the empty image, so nothing is red
        set_input(&mut session, "tex02.png");
        evaluate(&mut session, &pipeline);
        assert!(matches!(session.get_result("mask_image"), Some(Err(NodeError::Missing { .. }))));
        assert!(matches!(
            session.get_result("mask_or_empty"),
            Some(Ok(value)) if matches!(value.as_ref(), Value::Image(image) if image.get_pixels().iter().all(|pixel| pixel.get_alpha() == 0f32))
        ));
        let source: Vec<usize> = match session.get_result("src") {
            Some(Ok(value)) => match value.as_ref() {
                Value::Image(image) => image.get_indices().iter().map(|index| index.get_position()).collect(),
                _ => panic!(),
            },
            _ => panic!(),
        };
        assert_eq!(get_indices(&session), source);

        // Once the mask exists, it is read
        std::fs::copy(dir.join("masks/mask01.png"), dir.join("masks/mask02.png")).unwrap();
        evaluate(&mut session, &pipeline);
        assert!(matches!(session.get_result("mask_image"), Some(Ok(_))));
    }

    #[test]
    fn missing_files_block_as_missing_only_without_other_failures() {
        let dir = create_fixture("missing");
        let pipeline = parse(
            r#""gone": Load(path: "gone.png"),
               "src": Load(path: "{input}"),
               "bad": RangeMask(input: "src", ranges: ["Nope"]),
               "inverted": Invert(input: "gone"),
               "both": SetAlpha(input: "gone", mask: "bad"),
               "caught": Fallback(kind: Image, input: "inverted", otherwise: "src"),
               "not_caught": Fallback(kind: Image, input: "both", otherwise: "src"),"#,
        );
        let mut session = create_session(&dir, "texture.png");
        evaluate(&mut session, &pipeline);
        assert!(matches!(session.get_result("inverted"), Some(Err(NodeError::Blocked { missing: Some(_), .. }))));
        assert!(matches!(session.get_result("both"), Some(Err(NodeError::Blocked { missing: None, .. }))));
        assert!(matches!(session.get_result("caught"), Some(Ok(_))));
        assert!(matches!(session.get_result("not_caught"), Some(Err(_))));
    }

    #[test]
    fn numbers_drive_settings() {
        let dir = create_fixture("numbers");
        let pipeline = parse(
            r#""src": Load(path: "{input}"),
               "width": Size(input: "src", axis: Width),
               "half": Math(op: Divide, a: "width", b: 2.6),
               "rounded": Round(input: "half", mode: Down),
               "strip": Gradient(width: "half", height: "width", range: "Gray", from: 0.9, to: 0.1),
               "down": Gradient(width: "rounded", height: 1, range: "Gray", from: 0.9, to: 0.1),
               "placed": Combine(base: "src", over: (node: "strip", at: ("rounded", 1), wrap: false)),
               "zero": Math(op: Divide, a: 1, b: 0),
               "broken": Fill(width: "zero", height: 1, index: 0),
               "wrapped": Math(op: Modulo, a: -1, b: "width"),"#,
        );
        let mut session = create_session(&dir, "texture.png");
        evaluate(&mut session, &pipeline);
        let get_number = |node: &str| match session.get_result(node) {
            Some(Ok(value)) => match value.as_ref() {
                Value::Number(number) => *number,
                _ => panic!("{node} is not a number"),
            },
            other => panic!("{node}: {:?}", other.map(|result| result.as_ref().err())),
        };
        let get_size = |node: &str| match session.get_result(node) {
            Some(Ok(value)) => match value.as_ref() {
                Value::Image(image) => (image.get_width(), image.get_height()),
                _ => panic!("{node} is not an image"),
            },
            other => panic!("{node}: {:?}", other.map(|result| result.as_ref().err())),
        };
        assert_eq!(get_number("width"), 4f64);
        assert_eq!(get_number("rounded"), 1f64);
        assert_eq!(get_number("wrapped"), 3f64);
        // 4 / 2.6 = 1.54 rounds to 2 where a width is whole
        assert_eq!(get_size("strip"), (2, 4));
        assert_eq!(get_size("down"), (1, 1));
        assert_eq!(get_size("placed"), (4, 4));
        assert!(matches!(session.get_result("zero"), Some(Err(NodeError::Failed(problem))) if problem.contains("zero")));
        assert!(matches!(session.get_result("broken"), Some(Err(NodeError::Blocked { .. }))));
        // A number is no image: Gradient's width takes it, Combine's base does not
        let wrong = parse(r#""n": Number(value: 3), "c": Invert(input: "n"),"#);
        assert!(wrong.check_structure(&["c".to_string()]).is_err());
    }
}

