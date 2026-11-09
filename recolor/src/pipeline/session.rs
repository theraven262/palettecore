//! Evaluating a pipeline, keeping each node's result between evaluations
//! so that an edit only recomputes what depends on it

use std::collections::HashMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::SystemTime;

use dpal::LoadedImage;
use dpal::color_palette::{
    Amounts, ImageFormat, IndexedImage, LightnessOp, Mask, MaskType, Palette, PaletteError,
    PaletteIndex, PaletteMapping, PaletteRangeName, RangeId, RangeSelector,
};

use super::format::{Amount, Direction, Input, MapSource, Op, Pipeline};
use super::template::{expand_template, get_template_keys};

pub enum Value {
    Image(IndexedImage),
    Mask(Mask),
}

/// Why a node has no value
#[derive(Debug, Clone, PartialEq)]
pub enum NodeError {
    /// The node itself failed
    Failed(String),
    /// An input of the node has no value
    Blocked { input: String },
    /// A required input is not connected to any node
    Unconnected { field: &'static str },
    /// A path of the node uses a parameter without a value
    MissingParam { param: String },
}

impl fmt::Display for NodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NodeError::Failed(problem) => write!(f, "{problem}"),
            NodeError::Blocked { input } => write!(f, "input \"{input}\" has no value"),
            NodeError::Unconnected { field } => write!(f, "input \"{field}\" is not connected"),
            NodeError::MissingParam { param } => write!(f, "parameter {{{param}}} has no value"),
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
}

impl FileStamp {
    fn read(path: PathBuf) -> Self {
        let metadata = std::fs::metadata(&path).ok();
        FileStamp {
            modified: metadata.as_ref().and_then(|metadata| metadata.modified().ok()),
            len: metadata.map(|metadata| metadata.len()),
            path,
        }
    }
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

    pub fn get_palette(&self) -> Option<&Palette> {
        self.palette.as_ref().map(|loaded| loaded.palette.as_ref())
    }

    /// The result of the last evaluation of `node`, if it was evaluated
    pub fn get_result(&self, node: &str) -> Option<&NodeResult> {
        self.entries.get(node).map(|entry| &entry.result)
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
                .get_file_templates()
                .into_iter()
                .map(|template| self.expand_path(template).map(FileStamp::read))
                .collect(),
        }
    }

    fn compute(&self, palette: &Palette, op: &Op, key: &Key) -> NodeResult {
        if let Some(slot) = op
            .get_input_slots()
            .into_iter()
            .find(|slot| !slot.optional && slot.node.is_none())
        {
            return Err(NodeError::Unconnected { field: slot.field });
        }
        let missing = op
            .get_file_templates()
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
        let mut inputs = HashMap::new();
        for (input, _) in op.get_inputs() {
            match self.get_result(input) {
                Some(Ok(value)) => {
                    inputs.insert(input, Arc::clone(value));
                }
                _ => {
                    return Err(NodeError::Blocked {
                        input: input.to_string(),
                    });
                }
            }
        }
        let files = key
            .files
            .iter()
            .map(|file| file.as_ref().map(|stamp| stamp.path.as_path()).map_err(Clone::clone))
            .collect::<Result<Vec<_>, _>>()
            .map_err(NodeError::Failed)?;
        evaluate_op(palette, op, &inputs, &files)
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
        }
        .map_err(|error| error.to_string())
    }

    /// Saves every output of `pipeline`, returning the paths written
    pub fn write_outputs(&self, pipeline: &Pipeline) -> Result<Vec<PathBuf>, String> {
        pipeline
            .outputs
            .iter()
            .map(|(node, output)| {
                let path = self.expand_path(output.get_path())?;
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
/// files it reads (see `Op::get_file_templates`)
fn evaluate_op(
    palette: &Palette,
    op: &Op,
    inputs: &HashMap<&str, Arc<Value>>,
    files: &[&Path],
) -> Result<Value, String> {
    let get_image = |node: &str| match inputs[node].as_ref() {
        Value::Image(image) => image,
        Value::Mask(_) => unreachable!("kinds are checked before evaluation"),
    };
    let get_mask = |node: &str| match inputs[node].as_ref() {
        Value::Mask(mask) => mask,
        Value::Image(_) => unreachable!("kinds are checked before evaluation"),
    };
    let shift_lightness = |input: &str, op: LightnessOp, amounts: Amounts| {
        palette
            .apply_lightness(get_image(input), op, &amounts, RangeSelector::Own)
            .map(Value::Image)
            .map_err(|error| error.to_string())
    };
    let get_amounts = |input: &str, amount: &Amount| match amount {
        Amount::Constant(amount) => Ok(Amounts::Constant(*amount)),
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
                *scale,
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
        Op::Load { .. } => {
            Value::Image(palette.quantise_image(&LoadedImage::load(files[0]).map_err(wrap_error)?))
        }
        Op::Fill {
            width,
            height,
            index,
        } => {
            check_size(*width, *height)?;
            Value::Image(
                palette
                    .create_filled_image(*width, *height, PaletteIndex::from(*index))
                    .map_err(wrap_error)?,
            )
        }
        Op::Gradient {
            width,
            height,
            range,
            from,
            to,
            direction,
        } => {
            check_size(*width, *height)?;
            let range = resolve_range(palette, range)?;
            let get_progress = |position: usize, length: usize| match length {
                1 => 0f32,
                _ => position as f32 / (length - 1) as f32,
            };
            Value::Image(palette.create_lightness_image(*width, *height, range, |x, y| {
                let progress = match direction {
                    Direction::Horizontal => get_progress(x, *width),
                    Direction::Vertical => get_progress(y, *height),
                };
                (from + (to - from) * progress) * 100f32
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
                pivot: pivot.map(|pivot| pivot * 100f32),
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
            let amounts = match get_amounts(
                input,
                &Amount::From {
                    from: by.clone(),
                    scale: *strength,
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
        Op::Invert { input } => shift_lightness(input, LightnessOp::Invert, Amounts::Constant(0f32))?,
        Op::StepMask { input, lightness } => Value::Mask(get_image(input).make_mask(MaskType::Step {
            lightness: *lightness,
        })),
        Op::RangeMask { input, ranges } => {
            let ranges = resolve_ranges(palette, ranges).map_err(|problems| problems.join("; "))?;
            Value::Mask(get_image(input).make_range_mask(&ranges))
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
        Op::ScaleInt { input, factor } => {
            Value::Image(get_image(input).scale_int(*factor).map_err(wrap_error)?)
        }
        Op::Crop {
            input,
            x,
            y,
            width,
            height,
        } => Value::Image(
            get_image(input)
                .crop(*x, *y, *width, *height)
                .map_err(wrap_error)?,
        ),
        Op::Tile {
            input,
            width,
            height,
            at,
        } => Value::Image(
            get_image(input)
                .tile(*width, *height, at.0, at.1)
                .map_err(wrap_error)?,
        ),
        Op::Mirror { input, axis } => Value::Image(get_image(input).mirror((*axis).into())),
        Op::Rotate {
            input,
            quarter_turns,
        } => Value::Image(get_image(input).rotate(*quarter_turns)),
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
        let dir = std::env::temp_dir().join(format!("recolor-session-{name}-{}", std::process::id()));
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
            Some(&NodeError::Unconnected { field: "input" })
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
            Some(&NodeError::Blocked { input: "bad".to_string() })
        );
        assert!(matches!(session.get_result("fine"), Some(Ok(_))));

        // A missing file fails its node, and the node recovers once the
        // file exists
        let mut session = create_session(&dir, "later.png");
        evaluate(&mut session, &pipeline);
        assert!(matches!(session.get_result("src"), Some(Err(NodeError::Failed(_)))));
        std::fs::copy(dir.join("texture.png"), dir.join("later.png")).unwrap();
        evaluate(&mut session, &pipeline);
        assert!(matches!(session.get_result("fine"), Some(Ok(_))));
    }
}
