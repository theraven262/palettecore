//! One open pipeline: node list, graph, preview with pixel inspector, node
//! settings, parameters, running

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use eframe::egui::{
    self, Color32, ColorImage, Key, KeyboardShortcut, Modifiers, Pos2, Rect, Sense,
    Stroke, TextureHandle, TextureOptions, Vec2,
};
use recolor::batch::{check_batch_paths, list_files};
use recolor::pipeline::{
    Kind, Layer, NodeError, Op, Output, OutputFormat, PaintKind, Pipeline, Session, Value,
    run_pipeline,
};

use crate::editor::{self, Choices};
use crate::graph::{self, GraphAction, GraphState, Marked, NodeState};
use crate::paint::{self, Canvas, PaintAction, PaintState, Tool};
use crate::view::{ViewState, show_view};

/// How often files are checked for changes
const POLL_INTERVAL: Duration = Duration::from_millis(250);
/// Edits of one node closer together than this are undone together, so a
/// slider drag is one step
const UNDO_COALESCE: Duration = Duration::from_millis(800);
const THUMBNAIL_SIZE: f32 = 40f32;
/// Color of set mask pixels drawn over an image
const OVERLAY_COLOR: [u8; 4] = [255, 0, 255, 120];
const ERROR_COLOR: Color32 = Color32::from_rgb(230, 90, 90);
const WARNING_COLOR: Color32 = Color32::from_rgb(230, 180, 80);

const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const UNDO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Z);
const REDO: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::Z);

/// GPU copies of a node's result
struct Textures {
    view: TextureHandle,
    /// Translucent version of a mask, for drawing over images
    overlay: Option<TextureHandle>,
    width: usize,
    height: usize,
}

/// Progress of a batch run, shared with its thread
#[derive(Default)]
struct BatchProgress {
    done: usize,
    total: usize,
    written: usize,
    failures: Vec<String>,
    finished: bool,
}

struct BatchJob {
    progress: Arc<Mutex<BatchProgress>>,
    cancel: Arc<AtomicBool>,
}

/// What an undo step restores
enum UndoStep {
    Pipeline(Box<Pipeline>),
    /// A painted layer before a stroke, by absolute path
    Layer { path: PathBuf, layer: Layer },
}

/// A layer being painted, not yet written unless `dirty` is unset
struct EditedLayer {
    layer: Layer,
    dirty: bool,
}

#[derive(PartialEq)]
enum View {
    Graph,
    Preview,
}

pub struct Document {
    view: View,
    graph: GraphState,
    /// A rename that failed, shown under the name field
    rename_problem: Option<String>,
    /// Name typed for a new parameter
    new_param: String,
    pipeline_path: PathBuf,
    base_dir: PathBuf,
    /// Modification time and length of the pipeline file when last read or
    /// written
    pipeline_stamp: Option<(Option<SystemTime>, u64)>,
    /// The pipeline being edited
    pipeline: Option<Pipeline>,
    /// The pipeline as the file holds it
    saved: Option<Pipeline>,
    /// Nodes in evaluation order while the structure is valid, file order
    /// otherwise
    order: Vec<String>,
    /// Problems that stop evaluation; the last results stay on screen
    problems: Vec<String>,
    evaluation_problem: Option<String>,
    save_problem: Option<String>,
    /// The file changed on disk while there were unsaved edits
    external_change: bool,
    undo: Vec<UndoStep>,
    redo: Vec<UndoStep>,
    /// Layers being painted, by absolute path
    layers: HashMap<PathBuf, EditedLayer>,
    paint: PaintState,
    last_edit: Option<(String, Instant)>,
    /// Parameter values from the command line, applied to the pipeline
    /// once it loads
    initial_params: HashMap<String, String>,
    session: Session,
    textures: HashMap<String, Textures>,
    selected: Option<String>,
    /// Shown in the previews instead of the selected node, so one node can
    /// be watched while others are edited
    pinned: Option<String>,
    overlay: Option<String>,
    /// Zoom and tiling of the preview
    image_view: ViewState,
    /// Node the preview showed last, to fit a newly shown one
    image_view_node: Option<String>,
    /// Whether the graph has a preview beside it
    show_pane: bool,
    pane_view: ViewState,
    pane_view_node: Option<String>,
    /// Pixel under the pointer in the preview, from the previous frame
    hovered: Option<(usize, usize)>,
    last_poll: Option<Instant>,
    title: String,
    /// Result of the last Run: a summary or a problem
    run_message: Option<Result<String, String>>,
    batch_param: String,
    batch_directory: String,
    batch: Option<BatchJob>,
}

impl Document {
    pub fn new(pipeline_path: PathBuf, params: HashMap<String, String>) -> Self {
        let pipeline_path = std::path::absolute(&pipeline_path).unwrap_or(pipeline_path);
        let base_dir = pipeline_path.parent().map(Path::to_path_buf).unwrap_or_default();
        Document {
            view: View::Graph,
            graph: GraphState::default(),
            rename_problem: None,
            new_param: String::new(),
            pipeline_path,
            base_dir: base_dir.clone(),
            pipeline_stamp: None,
            pipeline: None,
            saved: None,
            order: vec![],
            problems: vec![],
            evaluation_problem: None,
            save_problem: None,
            external_change: false,
            undo: vec![],
            redo: vec![],
            layers: HashMap::new(),
            paint: PaintState::default(),
            last_edit: None,
            initial_params: params,
            session: Session::new(&base_dir),
            textures: HashMap::new(),
            selected: None,
            pinned: None,
            overlay: None,
            image_view: ViewState::default(),
            image_view_node: None,
            show_pane: true,
            pane_view: ViewState::default(),
            pane_view_node: None,
            hovered: None,
            last_poll: None,
            title: String::new(),
            run_message: None,
            batch_param: String::new(),
            batch_directory: String::new(),
            batch: None,
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.pipeline != self.saved || self.layers.values().any(|edited| edited.dirty)
    }

    fn get_stamp(&self) -> Option<(Option<SystemTime>, u64)> {
        std::fs::metadata(&self.pipeline_path)
            .ok()
            .map(|metadata| (metadata.modified().ok(), metadata.len()))
    }

    /// Reloads the pipeline file when it changed and re-evaluates; the
    /// session itself notices changed images, maps and palette files
    fn poll(&mut self, ctx: &egui::Context) {
        if self.last_poll.is_some_and(|last| last.elapsed() < POLL_INTERVAL) {
            return;
        }
        self.last_poll = Some(Instant::now());
        self.reload_if_changed();
        self.evaluate(ctx);
    }

    fn reload_if_changed(&mut self) {
        let stamp = self.get_stamp();
        if stamp.is_some() && stamp == self.pipeline_stamp {
            return;
        }
        self.pipeline_stamp = stamp;
        if self.is_dirty() {
            // Never discard edits silently
            self.external_change = true;
            return;
        }
        self.reload();
    }

    fn reload(&mut self) {
        self.external_change = false;
        match Pipeline::load(&self.pipeline_path) {
            Ok(pipeline) => {
                if let Some(current) = self.pipeline.take() {
                    // A reload can be undone like an edit
                    self.undo.push(UndoStep::Pipeline(Box::new(current)));
                }
                self.saved = Some(pipeline.clone());
                let mut pipeline = pipeline;
                // Values given on the command line are edits of the saved ones
                for (param, value) in std::mem::take(&mut self.initial_params) {
                    if let Some(saved) = pipeline.params.get_mut(&param) {
                        *saved = value;
                    }
                }
                self.set_pipeline(pipeline);
            }
            // The pipeline in memory stays on screen
            Err(problem) => self.problems = vec![problem],
        }
    }

    /// Makes `pipeline` the edited one and checks its structure
    fn set_pipeline(&mut self, pipeline: Pipeline) {
        // Every node is shown, not only those the outputs need
        let nodes: Vec<String> = pipeline.nodes.keys().cloned().collect();
        match pipeline.check_structure(&nodes) {
            Ok(structure) => {
                self.order = structure.order;
                self.problems.clear();
            }
            Err(problems) => {
                self.order = nodes;
                self.problems = problems;
            }
        }
        if !pipeline.params.contains_key(&self.batch_param) {
            // Usually the input; outputs then name files after it
            self.batch_param = pipeline
                .params
                .keys()
                .find(|param| param.as_str() == "input")
                .or(pipeline.params.keys().next())
                .cloned()
                .unwrap_or_default();
        }
        if !self.selected.as_ref().is_some_and(|node| pipeline.nodes.contains_key(node)) {
            self.selected = pipeline
                .outputs
                .keys()
                .next()
                .or(self.order.last())
                .cloned();
        }
        if !self.pinned.as_ref().is_some_and(|node| pipeline.nodes.contains_key(node)) {
            self.pinned = None;
        }
        if !self.overlay.as_ref().is_some_and(|node| pipeline.nodes.contains_key(node)) {
            self.overlay = None;
        }
        self.pipeline = Some(pipeline);
        // Evaluate on the next frame instead of waiting
        self.last_poll = None;
    }

    /// Parameters with values, as the pipeline declares them. The batch
    /// parameter without a value previews the batch folder's first file
    fn get_params(&self) -> HashMap<String, String> {
        let Some(pipeline) = &self.pipeline else {
            return HashMap::new();
        };
        let mut params = pipeline.get_param_values();
        if !params.contains_key(&self.batch_param)
            && pipeline.params.contains_key(&self.batch_param)
            && let Some(first) = self.get_batch_preview()
        {
            params.insert(self.batch_param.clone(), first.display().to_string());
        }
        params
    }

    /// The first file of the batch folder, if one is chosen
    fn get_batch_preview(&self) -> Option<PathBuf> {
        if self.batch_directory.is_empty() {
            return None;
        }
        list_files(&self.base_dir.join(&self.batch_directory))
            .ok()
            .and_then(|files| files.into_iter().next())
    }

    fn evaluate(&mut self, ctx: &egui::Context) {
        if !self.problems.is_empty() {
            return;
        }
        let params = self.get_params();
        let Some(pipeline) = &self.pipeline else {
            return;
        };
        if pipeline.palette.image.is_empty() || pipeline.palette.ranges.is_empty() {
            self.evaluation_problem = Some("Choose the palette image and its ranges file above to start.".to_string());
            return;
        }
        self.session.set_params(params);
        match self.session.evaluate(pipeline, &self.order) {
            Ok(recomputed) => {
                self.evaluation_problem = None;
                for node in recomputed {
                    self.update_textures(ctx, &node);
                }
            }
            Err(problem) => self.evaluation_problem = Some(problem),
        }
        let session = &self.session;
        self.textures
            .retain(|node, _| matches!(session.get_result(node), Some(Ok(_))));
    }

    /// Changes the pipeline as one undo step; quick successive changes with
    /// the same `key` (a slider drag, moving a node) are merged
    fn apply_change(&mut self, key: &str, change: impl FnOnce(&mut Pipeline)) {
        let Some(current) = self.pipeline.clone() else {
            return;
        };
        let mut edited = current.clone();
        change(&mut edited);
        if edited == current {
            return;
        }
        let coalesce = self
            .last_edit
            .as_ref()
            .is_some_and(|(last, time)| last == key && time.elapsed() < UNDO_COALESCE);
        if !coalesce {
            self.undo.push(UndoStep::Pipeline(Box::new(current)));
        }
        self.redo.clear();
        self.last_edit = Some((key.to_string(), Instant::now()));
        self.set_pipeline(edited);
    }

    fn apply_graph_action(&mut self, action: GraphAction) {
        match action {
            GraphAction::Select(node) => self.selected = Some(node),
            GraphAction::Open(node) => {
                // Previewing another node ends a pin
                if self.pinned.as_ref().is_some_and(|pinned| *pinned != node) {
                    self.pinned = None;
                }
                self.selected = Some(node);
                self.view = View::Preview;
            }
            GraphAction::TogglePin(node) => self.toggle_pin(node),
            GraphAction::Move { node, position } => {
                self.apply_change(&format!("move {node}"), |pipeline| {
                    pipeline.layout.insert(node, position);
                });
            }
            GraphAction::Connect {
                node,
                field,
                source,
            } => self.apply_change("connect", |pipeline| {
                if let Some(op) = pipeline.nodes.get_mut(&node) {
                    op.set_input(field, &source);
                }
            }),
            GraphAction::Disconnect { node, field } => self.apply_change("disconnect", |pipeline| {
                if let Some(op) = pipeline.nodes.get_mut(&node) {
                    op.remove_input(field);
                }
            }),
            GraphAction::Add {
                type_name,
                position,
            } => self.add_node(type_name, position),
            GraphAction::Duplicate(node) => {
                let mut added = None;
                self.apply_change("duplicate", |pipeline| {
                    let Some(op) = pipeline.nodes.get(&node).cloned() else {
                        return;
                    };
                    let (x, y) = pipeline.layout.get(&node).copied().unwrap_or_default();
                    added = Some(pipeline.add_node(&node, op, (x + 30, y + 30)));
                });
                if added.is_some() {
                    self.selected = added;
                }
            }
            GraphAction::Delete(node) => self.delete_node(&node),
            GraphAction::ToggleOutput(node) => self.apply_change("output", |pipeline| {
                if pipeline.outputs.shift_remove(&node).is_none() {
                    pipeline.outputs.insert(node.clone(), Output::Path(format!("{node}.png")));
                }
            }),
        }
    }

    /// Adds a node with its inputs not connected
    fn add_node(&mut self, type_name: &str, position: (i32, i32)) {
        let range = self
            .session
            .get_palette()
            .and_then(|palette| {
                let ranges = palette.get_range_set();
                ranges.get_range_ids().next().map(|range| ranges.get_range_name(range).to_string())
            })
            .unwrap_or_default();
        let Some(op) = Op::create(type_name, "", "", &range) else {
            return;
        };
        let mut added = None;
        self.apply_change("add", |pipeline| {
            let name = pipeline.add_node(&type_name.to_lowercase(), op, position);
            // A layer per texture when there is an input to name it after
            if let Some(Op::Paint { path, .. }) = pipeline.nodes.get_mut(&name) {
                let params: Vec<String> = pipeline.params.keys().cloned().collect();
                let per = params.iter().any(|param| param == "input").then_some("input");
                *path = editor::create_layer_path(&format!("paint/{name}.png"), &params, per);
            }
            added = Some(name);
        });
        self.selected = added;
    }

    fn delete_node(&mut self, node: &str) {
        self.apply_change("delete", |pipeline| pipeline.remove_node(node));
        if self.selected.as_deref() == Some(node) {
            self.selected = None;
        }
        if self.pinned.as_deref() == Some(node) {
            self.pinned = None;
        }
    }

    fn toggle_pin(&mut self, node: String) {
        self.pinned = match self.pinned.as_ref() == Some(&node) {
            true => None,
            false => Some(node),
        };
    }

    /// The node the previews show: the pinned one, otherwise the selected
    fn get_shown_node(&self) -> Option<String> {
        self.pinned.clone().or_else(|| self.selected.clone())
    }

    fn rename_node(&mut self, old: &str, new: &str) {
        let mut result = Ok(());
        self.apply_change("rename", |pipeline| result = pipeline.rename_node(old, new));
        match result {
            Ok(()) => {
                self.rename_problem = None;
                self.selected = Some(new.to_string());
                if self.overlay.as_deref() == Some(old) {
                    self.overlay = Some(new.to_string());
                }
                if self.pinned.as_deref() == Some(old) {
                    self.pinned = Some(new.to_string());
                }
            }
            Err(problem) => self.rename_problem = Some(problem),
        }
    }

    fn apply_undo(&mut self) {
        if let Some(step) = self.undo.pop()
            && let Some(inverse) = self.apply_step(step)
        {
            self.redo.push(inverse);
        }
    }

    fn apply_redo(&mut self) {
        if let Some(step) = self.redo.pop()
            && let Some(inverse) = self.apply_step(step)
        {
            self.undo.push(inverse);
        }
    }

    /// Restores a step, returning the step that restores the state before
    fn apply_step(&mut self, step: UndoStep) -> Option<UndoStep> {
        self.last_edit = None;
        match step {
            UndoStep::Pipeline(pipeline) => {
                let current = self.pipeline.take();
                self.set_pipeline(*pipeline);
                current.map(|current| UndoStep::Pipeline(Box::new(current)))
            }
            UndoStep::Layer { path, layer } => {
                // After saving, the current layer is in its file
                let current = self.get_layer(&path, layer.get_width(), layer.get_height()).clone();
                self.set_layer(path.clone(), layer);
                Some(UndoStep::Layer { path, layer: current })
            }
        }
    }

    /// The layer at `path` for painting on a `width`×`height` canvas: as
    /// edited, as in its file, or empty
    fn get_layer(&mut self, path: &Path, width: usize, height: usize) -> &mut Layer {
        let edited = self.layers.entry(path.to_path_buf()).or_insert_with(|| {
            let layer = match path.exists() {
                true => Layer::load(path).unwrap_or_else(|_| Layer::create_empty(width, height)),
                false => Layer::create_empty(width, height),
            };
            EditedLayer { layer, dirty: false }
        });
        if (edited.layer.get_width(), edited.layer.get_height()) != (width, height) {
            edited.layer = edited.layer.create_resized(width, height);
        }
        &mut edited.layer
    }

    /// Replaces a painted layer and shows it right away
    fn set_layer(&mut self, path: PathBuf, layer: Layer) {
        self.session.set_layer(path.clone(), Arc::new(layer.clone()));
        self.layers.insert(path, EditedLayer { layer, dirty: true });
        self.last_poll = None;
    }

    /// Saves the pipeline; returns whether it worked
    pub fn save(&mut self) -> bool {
        let Some(pipeline) = &self.pipeline else {
            return false;
        };
        let previous = std::fs::read_to_string(&self.pipeline_path).unwrap_or_default();
        let result = pipeline
            .create_text_with_header(&previous)
            .and_then(|text| {
                std::fs::write(&self.pipeline_path, text)
                    .map_err(|error| format!("cannot write {}: {error}", self.pipeline_path.display()))
            });
        // Layers nobody painted on that have no file yet stay without one
        let result = result.and_then(|()| {
            self.layers
                .iter()
                .filter(|(path, edited)| edited.dirty && !(edited.layer.is_empty() && !path.exists()))
                .try_for_each(|(path, edited)| edited.layer.save(path))
        });
        match result {
            Ok(()) => {
                // Saved layers are read from their files again, so edits in
                // other programs show
                for path in self.layers.keys() {
                    self.session.remove_layer(path);
                }
                self.layers.clear();
                self.saved = Some(pipeline.clone());
                self.pipeline_stamp = self.get_stamp();
                self.external_change = false;
                self.save_problem = None;
                true
            }
            Err(problem) => {
                self.save_problem = Some(problem);
                false
            }
        }
    }

    /// Writes the outputs from the results on screen
    fn run_outputs(&mut self) {
        self.run_message = Some(self.write_outputs());
    }

    fn write_outputs(&self) -> Result<String, String> {
        let pipeline = self.pipeline.as_ref().ok_or("no pipeline is loaded")?;
        if pipeline.outputs.is_empty() {
            return Err("the pipeline has no outputs".to_string());
        }
        let mut problems = self.problems.clone();
        problems.extend(pipeline.check_params(&self.get_params(), true));
        for node in pipeline.outputs.keys() {
            match self.session.get_result(node) {
                Some(Ok(_)) => (),
                Some(Err(error)) => problems.push(format!("output \"{node}\": {error}")),
                None => problems.push(format!("output \"{node}\" was not evaluated")),
            }
        }
        if !problems.is_empty() {
            return Err(problems.join("; "));
        }
        let written = self.session.write_outputs(pipeline)?;
        Ok(format!(
            "wrote {}",
            written
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ))
    }

    /// Runs the pipeline as edited once per file of the batch directory,
    /// on another thread
    fn start_batch(&mut self, ctx: &egui::Context) {
        match self.prepare_batch() {
            Ok((pipeline, structure, files, params)) => {
                let progress = Arc::new(Mutex::new(BatchProgress {
                    total: files.len(),
                    ..Default::default()
                }));
                let cancel = Arc::new(AtomicBool::new(false));
                let (shared, cancelled) = (Arc::clone(&progress), Arc::clone(&cancel));
                let (param, base_dir, ctx) = (self.batch_param.clone(), self.base_dir.clone(), ctx.clone());
                std::thread::spawn(move || {
                    for file in files {
                        if cancelled.load(Ordering::Relaxed) {
                            break;
                        }
                        let mut params = params.clone();
                        params.insert(param.clone(), file.display().to_string());
                        let result = run_pipeline(&pipeline, &structure, &base_dir, params, &[]);
                        let mut progress = shared.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                        progress.done += 1;
                        match result {
                            Ok(written) => progress.written += written.len(),
                            Err(problem) => progress.failures.push(format!("{}: {problem}", file.display())),
                        }
                        drop(progress);
                        ctx.request_repaint();
                    }
                    shared.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).finished = true;
                    ctx.request_repaint();
                });
                self.batch = Some(BatchJob { progress, cancel });
                self.run_message = None;
            }
            Err(problem) => self.run_message = Some(Err(problem)),
        }
    }

    #[allow(clippy::type_complexity)]
    fn prepare_batch(
        &self,
    ) -> Result<(Pipeline, recolor::pipeline::Structure, Vec<PathBuf>, HashMap<String, String>), String> {
        let pipeline = self.pipeline.clone().ok_or("no pipeline is loaded")?;
        if pipeline.outputs.is_empty() {
            return Err("the pipeline has no outputs".to_string());
        }
        let structure = pipeline
            .check_structure(&[])
            .map_err(|problems| problems.join("; "))?;
        let param = &self.batch_param;
        check_batch_paths(param, pipeline.outputs.values().map(|output| output.get_path()))?;
        if self.batch_directory.is_empty() {
            return Err("choose a directory to run over".to_string());
        }
        let files = list_files(&self.base_dir.join(&self.batch_directory))?;
        let mut params = self.get_params();
        params.remove(param);
        let mut check = params.clone();
        check.insert(param.clone(), String::new());
        let problems = pipeline.check_params(&check, true);
        if !problems.is_empty() {
            return Err(problems.join("; "));
        }
        Ok((pipeline, structure, files, params))
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.input_mut(|input| input.consume_shortcut(&SAVE)) {
            self.save();
        }
        // Text fields have their own undo
        if ctx.memory(|memory| memory.focused().is_some()) {
            return;
        }
        if ctx.input_mut(|input| input.consume_shortcut(&REDO)) {
            self.apply_redo();
        } else if ctx.input_mut(|input| input.consume_shortcut(&UNDO)) {
            self.apply_undo();
        }
        if self.view == View::Preview {
            for (key, tool) in [
                (Key::B, Tool::Pencil),
                (Key::E, Tool::Eraser),
                (Key::I, Tool::Picker),
                (Key::G, Tool::Fill),
                (Key::L, Tool::Line),
                (Key::R, Tool::Rectangle),
            ] {
                if ctx.input(|input| input.key_pressed(key)) {
                    self.paint.tool = tool;
                }
            }
        }
        if self.view == View::Graph
            && ctx.input(|input| input.key_pressed(Key::Delete))
            && let Some(node) = self.selected.clone()
        {
            self.delete_node(&node);
        }
        if self.view == View::Graph
            && ctx.input(|input| input.key_pressed(Key::P))
            && let Some(node) = self.selected.clone()
        {
            self.toggle_pin(node);
        }
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        let name = self
            .pipeline_path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        let title = match self.is_dirty() {
            true => format!("• {name} — recolor"),
            false => format!("{name} — recolor"),
        };
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    fn update_textures(&mut self, ctx: &egui::Context, node: &str) {
        let (Some(Ok(value)), Some(palette)) = (self.session.get_result(node), self.session.get_palette())
        else {
            self.textures.remove(node);
            return;
        };
        let load = |name: String, size: [usize; 2], rgba: &[u8]| {
            ctx.load_texture(
                name,
                ColorImage::from_rgba_unmultiplied(size, rgba),
                TextureOptions::NEAREST,
            )
        };
        let textures = match value.as_ref() {
            Value::Image(image) => {
                let size = [image.get_width(), image.get_height()];
                Textures {
                    view: load(node.to_string(), size, &palette.create_rgba8(image)),
                    overlay: None,
                    width: size[0],
                    height: size[1],
                }
            }
            Value::Mask(mask) => {
                let size = [mask.get_width(), mask.get_height()];
                let create_rgba = |set: [u8; 4], unset: [u8; 4]| -> Vec<u8> {
                    mask.get_values()
                        .iter()
                        .flat_map(|value| if *value { set } else { unset })
                        .collect()
                };
                Textures {
                    view: load(node.to_string(), size, &create_rgba([255; 4], [0, 0, 0, 255])),
                    overlay: Some(load(
                        format!("{node} overlay"),
                        size,
                        &create_rgba(OVERLAY_COLOR, [0; 4]),
                    )),
                    width: size[0],
                    height: size[1],
                }
            }
        };
        self.textures.insert(node.to_string(), textures);
    }

    fn show_header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.strong(self.pipeline_path.display().to_string());
            if self.is_dirty() {
                ui.colored_label(WARNING_COLOR, "unsaved");
            }
            if ui
                .add_enabled(self.is_dirty(), egui::Button::new("Save"))
                .on_hover_text("Ctrl+S; comments inside the pipeline are not kept")
                .clicked()
            {
                self.save();
            }
            ui.separator();
            if ui
                .add_enabled(!self.undo.is_empty(), egui::Button::new("Undo"))
                .on_hover_text("Ctrl+Z")
                .clicked()
            {
                self.apply_undo();
            }
            if ui
                .add_enabled(!self.redo.is_empty(), egui::Button::new("Redo"))
                .on_hover_text("Ctrl+Shift+Z")
                .clicked()
            {
                self.apply_redo();
            }
        });
        if self.external_change {
            ui.horizontal(|ui| {
                ui.colored_label(WARNING_COLOR, "The file changed on disk while you have unsaved edits.");
                if ui.button("Load the file (discard my edits)").clicked() {
                    self.reload();
                }
                if ui.button("Keep my edits").clicked() {
                    self.external_change = false;
                }
            });
        }
        self.show_settings(ui);
        ui.separator();
        self.show_run(ui);
        for problem in self
            .problems
            .iter()
            .chain(&self.evaluation_problem)
            .chain(&self.save_problem)
        {
            ui.colored_label(ERROR_COLOR, problem);
        }
    }

    /// Palette files and parameters
    fn show_settings(&mut self, ui: &mut egui::Ui) {
        let Some(pipeline) = &self.pipeline else {
            return;
        };
        let (mut image, mut ranges) = (pipeline.palette.image.clone(), pipeline.palette.ranges.clone());
        let declared = pipeline.params.clone();
        let mut param_changes = vec![];
        let mut removed = None;
        let mut palette_changed = false;
        egui::Grid::new("settings").num_columns(2).show(ui, |ui| {
            for (label, value, filter) in [
                ("palette image", &mut image, ("image", &["png", "bmp", "gif", "tga"][..])),
                ("palette ranges", &mut ranges, ("ranges", &["ranges"][..])),
            ] {
                ui.label(label);
                ui.horizontal(|ui| {
                    if ui.button("File…").clicked()
                        && let Some(path) = create_dialog(value, &self.base_dir)
                            .add_filter(filter.0, filter.1)
                            .pick_file()
                    {
                        *value = editor::get_relative_path(&path, &self.base_dir);
                        palette_changed = true;
                    }
                    palette_changed |= editor::edit_path(ui, label, value);
                });
                ui.end_row();
            }
            for (param, mut value) in declared {
                ui.label(&param);
                ui.horizontal(|ui| {
                    if ui.small_button("✕").on_hover_text("remove the parameter").clicked() {
                        removed = Some(param.clone());
                    }
                    let hint = match param == self.batch_param && !self.batch_directory.is_empty() {
                        true => "empty: previews the first file of the batch folder".to_string(),
                        false => format!("a path; use it in paths as {{{param}}} or {{{param}_stem}}"),
                    };
                    let picked = show_path_pickers(ui, &mut value, &self.base_dir);
                    let edit = egui::TextEdit::singleline(&mut value)
                        .desired_width(f32::INFINITY)
                        .hint_text(hint);
                    if ui.add(edit).changed() || picked {
                        param_changes.push((param.clone(), value.clone()));
                    }
                });
                ui.end_row();
            }
            ui.label("");
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.new_param)
                        .desired_width(120f32)
                        .hint_text("name"),
                );
                let name = self.new_param.trim().to_string();
                let valid = !name.is_empty()
                    && name.chars().all(|character| character.is_alphanumeric() || character == '_')
                    && !self.pipeline.as_ref().is_some_and(|pipeline| pipeline.params.contains_key(&name));
                if ui
                    .add_enabled(valid, egui::Button::new("Add parameter"))
                    .on_hover_text("a value set here or per file in a batch, used in paths as {name}")
                    .clicked()
                {
                    self.apply_change("parameters", |pipeline| {
                        pipeline.params.insert(name, String::new());
                    });
                    self.new_param.clear();
                }
            });
            ui.end_row();
        });
        if palette_changed {
            self.apply_change("palette", |pipeline| {
                pipeline.palette.image = image;
                pipeline.palette.ranges = ranges;
            });
        }
        if let Some(param) = removed {
            self.apply_change("parameters", |pipeline| {
                pipeline.params.shift_remove(&param);
            });
        }
        for (param, value) in param_changes {
            // Typing in one field is one undo step
            self.apply_change(&format!("parameter {param}"), |pipeline| {
                pipeline.params.insert(param, value);
            });
        }
    }

    /// Run and batch controls
    fn show_run(&mut self, ui: &mut egui::Ui) {
        let running = self.batch.as_ref().is_some_and(|job| {
            !job.progress.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).finished
        });
        let params: Vec<String> = self
            .pipeline
            .as_ref()
            .map(|pipeline| pipeline.params.keys().cloned().collect())
            .unwrap_or_default();
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!running, egui::Button::new("Run"))
                .on_hover_text("write the outputs shown, as edited")
                .clicked()
            {
                self.run_outputs();
            }
            ui.separator();
            ui.label("Batch: run once per file, setting");
            egui::ComboBox::from_id_salt("batch param")
                .selected_text(self.batch_param.as_str())
                .show_ui(ui, |ui| {
                    for param in params {
                        let label = param.clone();
                        ui.selectable_value(&mut self.batch_param, param, label);
                    }
                });
            ui.label("to each file in");
            if ui.button("Folder…").clicked()
                && let Some(folder) = create_dialog(&self.batch_directory, &self.base_dir).pick_folder()
            {
                self.batch_directory = folder.display().to_string();
            }
            ui.add(
                egui::TextEdit::singleline(&mut self.batch_directory)
                    .desired_width(240f32)
                    .hint_text("directory"),
            );
            match running {
                true => {
                    if ui.button("Cancel").clicked()
                        && let Some(job) = &self.batch
                    {
                        job.cancel.store(true, Ordering::Relaxed);
                    }
                }
                false => {
                    if ui.button("Start").clicked() {
                        self.start_batch(ui.ctx());
                    }
                }
            }
        });
        if let Some(job) = &self.batch {
            let progress = job.progress.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            let fraction = match progress.total {
                0 => 1f32,
                total => progress.done as f32 / total as f32,
            };
            let state = match (progress.finished, job.cancel.load(Ordering::Relaxed)) {
                (true, true) => "cancelled",
                (true, false) => "finished",
                (false, _) => "running",
            };
            ui.add(egui::ProgressBar::new(fraction).text(format!(
                "{state}: {} of {} files, {} written, {} failed",
                progress.done,
                progress.total,
                progress.written,
                progress.failures.len()
            )));
            if !progress.failures.is_empty() {
                egui::CollapsingHeader::new(format!("{} failed", progress.failures.len()))
                    .id_salt("batch failures")
                    .show(ui, |ui| {
                        for failure in &progress.failures {
                            ui.colored_label(ERROR_COLOR, failure);
                        }
                    });
            }
        }
        match &self.run_message {
            Some(Ok(message)) => {
                ui.label(message);
            }
            Some(Err(problem)) => {
                ui.colored_label(ERROR_COLOR, problem);
            }
            None => (),
        }
    }

    fn show_nodes(&mut self, ui: &mut egui::Ui) {
        let Some(pipeline) = &self.pipeline else {
            return;
        };
        let mut clicked = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            for node in &self.order {
                let selected = self.selected.as_ref() == Some(node);
                let fill = match selected {
                    true => ui.visuals().selection.bg_fill,
                    false => Color32::TRANSPARENT,
                };
                let response = egui::Frame::new()
                    .fill(fill)
                    .inner_margin(4f32)
                    .corner_radius(4f32)
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            self.show_thumbnail(ui, node);
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.strong(node);
                                    ui.weak(pipeline.nodes[node].get_name());
                                });
                                self.show_status(ui, node, pipeline);
                            });
                        });
                    })
                    .response
                    .interact(Sense::click());
                if response.clicked() {
                    clicked = Some(node.clone());
                }
            }
        });
        if let Some(node) = clicked
            && self.selected.as_ref() != Some(&node)
        {
            self.selected = Some(node);
        }
    }

    fn show_thumbnail(&self, ui: &mut egui::Ui, node: &str) {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(THUMBNAIL_SIZE), Sense::hover());
        let Some(textures) = self.textures.get(node) else {
            ui.painter().rect_filled(rect, 2f32, Color32::from_gray(40));
            return;
        };
        let scale = THUMBNAIL_SIZE / textures.width.max(textures.height) as f32;
        // Thin images such as 1-pixel gradients stay visible
        let size = (Vec2::new(textures.width as f32, textures.height as f32) * scale).max(Vec2::splat(6f32));
        let rect = Rect::from_center_size(rect.center(), size);
        paint_texture(ui.painter(), &textures.view, rect);
    }

    fn show_status(&self, ui: &mut egui::Ui, node: &str, pipeline: &Pipeline) {
        match self.session.get_result(node) {
            Some(Ok(value)) => {
                let text = match value.as_ref() {
                    Value::Image(image) => format!("{}×{} image", image.get_width(), image.get_height()),
                    Value::Mask(mask) => format!("{}×{} mask", mask.get_width(), mask.get_height()),
                };
                ui.weak(text);
            }
            Some(Err(NodeError::Failed(problem))) => {
                ui.colored_label(ERROR_COLOR, problem);
            }
            Some(Err(NodeError::Blocked { input })) => {
                ui.weak(format!("waiting for \"{input}\""));
            }
            Some(Err(error @ (NodeError::Unconnected { .. } | NodeError::MissingParam { .. }))) => {
                ui.weak(error.to_string());
            }
            None => {
                ui.weak("not evaluated");
            }
        }
        if let Some(output) = pipeline.outputs.get(node) {
            ui.weak(format!("→ {}", output.get_path()));
        }
    }

    fn show_preview(&mut self, ui: &mut egui::Ui) {
        self.hovered = None;
        let Some(node) = self.get_shown_node() else {
            ui.weak("no node selected");
            return;
        };
        if self.image_view_node.as_ref() != Some(&node) {
            self.image_view.request_fit();
            self.image_view_node = Some(node.clone());
        }
        match self.session.get_result(&node) {
            Some(Err(error @ NodeError::MissingParam { .. })) => {
                ui.weak(format!("{node}: {error}. Set it in the header, or choose a batch folder to preview its first file."));
                return;
            }
            Some(Err(error @ (NodeError::Unconnected { .. } | NodeError::Blocked { .. }))) => {
                ui.weak(format!("{node}: {error}"));
                return;
            }
            Some(Err(error)) => {
                ui.colored_label(ERROR_COLOR, format!("{node}: {error}"));
                return;
            }
            _ => (),
        }
        if let Some(Op::Paint { .. }) = self.pipeline.as_ref().and_then(|pipeline| pipeline.nodes.get(&node)) {
            self.show_paint_canvas(ui, &node);
            return;
        }
        let Some(textures) = self.textures.get(&node) else {
            ui.weak("no result yet");
            return;
        };
        let (width, height) = (textures.width, textures.height);
        self.show_preview_toolbar(ui, &node, width, height);

        let textures = &self.textures[&node];
        let overlay = self
            .overlay
            .as_ref()
            .and_then(|mask| self.textures.get(mask))
            .filter(|mask| mask.width == width && mask.height == height)
            .and_then(|mask| mask.overlay.as_ref());
        let shown: Vec<&TextureHandle> = std::iter::once(&textures.view).chain(overlay).collect();
        self.hovered = show_view(ui, &mut self.image_view, width, height, &shown, false, |_, _, _, _| ());
    }


    /// Pins the shown node, or unpins it
    fn show_pin_button(&mut self, ui: &mut egui::Ui, node: &str) {
        let pinned = self.pinned.as_deref() == Some(node);
        let label = match pinned {
            true => "Unpin",
            false => "Pin",
        };
        if ui
            .selectable_label(pinned, label)
            .on_hover_text("keep showing this node while selecting and editing others (P in the graph)")
            .clicked()
        {
            self.toggle_pin(node.to_string());
        }
    }

    /// The preview beside the graph: the shown node's result, without
    /// painting
    fn show_pane(&mut self, ui: &mut egui::Ui) {
        self.hovered = None;
        let Some(node) = self.get_shown_node() else {
            ui.weak("no node selected");
            return;
        };
        if self.pane_view_node.as_ref() != Some(&node) {
            self.pane_view.request_fit();
            self.pane_view_node = Some(node.clone());
        }
        ui.horizontal_wrapped(|ui| {
            ui.strong(&node);
            self.show_pin_button(ui, &node);
            self.pane_view.show_controls(ui);
        });
        match self.session.get_result(&node) {
            Some(Err(error @ NodeError::Failed(_))) => {
                ui.colored_label(ERROR_COLOR, error.to_string());
                return;
            }
            Some(Err(error)) => {
                ui.weak(error.to_string());
                return;
            }
            _ => (),
        }
        let Some(textures) = self.textures.get(&node) else {
            ui.weak("no result yet");
            return;
        };
        let (width, height) = (textures.width, textures.height);
        self.hovered = show_view(ui, &mut self.pane_view, width, height, &[&textures.view], false, |_, _, _, _| ());
    }

    /// The preview of a Paint node: a canvas painting its layer
    fn show_paint_canvas(&mut self, ui: &mut egui::Ui, node: &str) {
        let Some(Op::Paint {
            path, kind, reference, ..
        }) = self.pipeline.as_ref().and_then(|pipeline| pipeline.nodes.get(node)).cloned()
        else {
            return;
        };
        if path.is_empty() {
            ui.weak("Set a layer file in the inspector to paint.");
            return;
        }
        let layer_path = match self.session.expand_path(&path) {
            Ok(layer_path) => layer_path,
            Err(problem) => {
                ui.colored_label(ERROR_COLOR, problem);
                return;
            }
        };
        let Some(textures) = self.textures.get(node) else {
            ui.weak("no result yet");
            return;
        };
        let (width, height) = (textures.width, textures.height);
        self.show_paint_toolbar(ui, node, kind, width, height);

        let same_size = |other: &&Textures| other.width == width && other.height == height;
        let reference = reference.filter(|reference| !reference.is_empty());
        let viewed = self.paint.view.clone().filter(|view| self.textures.get(view).is_some_and(|other| same_size(&other)));
        let textures = &self.textures[node];
        let layer_texture = match kind {
            PaintKind::Image => Some(&textures.view),
            PaintKind::Mask => textures.overlay.as_ref(),
        };
        let shown: Vec<&TextureHandle> = match &viewed {
            Some(view) => vec![&self.textures[view].view],
            None => reference
                .as_ref()
                .and_then(|reference| self.textures.get(reference))
                .filter(same_size)
                .map(|reference| &reference.view)
                .into_iter()
                .chain(layer_texture)
                .collect(),
        };
        // The picker takes what is shown: the viewed result, the reference,
        // or the layer
        let source = viewed.clone().or(reference.clone()).unwrap_or(node.to_string());
        let session = &self.session;
        let pick = |x: usize, y: usize| -> Option<u8> {
            match session.get_result(&source) {
                Some(Ok(value)) => match value.as_ref() {
                    Value::Image(image) => {
                        let pixel = image.get_pixels().get(y * image.get_width() + x)?;
                        (pixel.get_alpha() > 0f32).then(|| pixel.get_index().get_position() as u8)
                    }
                    Value::Mask(_) => None,
                },
                _ => None,
            }
        };
        // Fills spread over pixels of one range in what is shown; on the
        // layer alone, over pixels of one value
        let by_range = source != node;
        let region = |x: usize, y: usize| -> u64 {
            match session.get_result(&source) {
                Some(Ok(value)) => match value.as_ref() {
                    Value::Image(image) => match image.get_pixels().get(y * image.get_width() + x) {
                        Some(pixel) if pixel.get_alpha() > 0f32 => match by_range {
                            true => {
                                let mut hasher = std::hash::DefaultHasher::new();
                                std::hash::Hash::hash(&pixel.get_range(), &mut hasher);
                                std::hash::Hasher::finish(&hasher)
                            }
                            false => pixel.get_index().get_position() as u64,
                        },
                        _ => u64::MAX,
                    },
                    Value::Mask(mask) => mask.get_values().get(y * mask.get_width() + x).copied().unwrap_or_default() as u64,
                },
                _ => u64::MAX,
            }
        };
        let canvas = Canvas {
            width,
            height,
            textures: shown,
            pencil_value: match kind {
                PaintKind::Image => self.paint.index,
                PaintKind::Mask => 255,
            },
            pick: &pick,
            region: &region,
        };
        let (actions, hovered) = paint::show_canvas(ui, &mut self.paint, &mut self.image_view, &canvas);
        self.hovered = hovered;
        for action in actions {
            match action {
                PaintAction::Begin => {
                    let before = self.get_layer(&layer_path, width, height).clone();
                    self.undo.push(UndoStep::Layer {
                        path: layer_path.clone(),
                        layer: before,
                    });
                    self.redo.clear();
                    self.last_edit = None;
                }
                PaintAction::Paint { pixels, value } => {
                    let mut layer = self.get_layer(&layer_path, width, height).clone();
                    for (x, y) in pixels {
                        layer.set(x, y, value);
                    }
                    self.set_layer(layer_path.clone(), layer);
                }
                PaintAction::Pick(index) => {
                    self.paint.index = index;
                    self.paint.tool = Tool::Pencil;
                }
            }
        }
    }

    fn show_paint_toolbar(&mut self, ui: &mut egui::Ui, node: &str, kind: PaintKind, width: usize, height: usize) {
        let colors = self.session.get_palette().map(|palette| palette.get_rgba8_colors()).unwrap_or_default();
        let get_range_name = |index: usize| -> String {
            self.session
                .get_palette()
                .map(|palette| {
                    let ranges = palette.get_range_set();
                    ranges.get_range_name(ranges.get_core_range(index.into())).to_string()
                })
                .unwrap_or_default()
        };
        // Results of the same size can be shown while painting
        let views: Vec<String> = self
            .order
            .iter()
            .filter(|other| other.as_str() != node)
            .filter(|other| {
                self.textures.get(*other).is_some_and(|textures| {
                    textures.overlay.is_none() && textures.width == width && textures.height == height
                })
            })
            .cloned()
            .collect();
        // Wraps onto more rows in a narrow window instead of running under
        // the side panels
        ui.horizontal_wrapped(|ui| {
            self.image_view.show_controls(ui);
            ui.separator();
            ui.selectable_value(&mut self.paint.tool, Tool::Pencil, "Pencil").on_hover_text("B; the right button erases with any tool");
            ui.selectable_value(&mut self.paint.tool, Tool::Eraser, "Eraser").on_hover_text("E");
            ui.selectable_value(&mut self.paint.tool, Tool::Fill, "Fill").on_hover_text(
                "G: the connected pixels of one range in what is shown (one value on the layer alone); Shift: all of them",
            );
            ui.selectable_value(&mut self.paint.tool, Tool::Line, "Line").on_hover_text("L: drag");
            ui.selectable_value(&mut self.paint.tool, Tool::Rectangle, "Rectangle")
                .on_hover_text("R: drag; filled, Shift for the outline");
            if kind == PaintKind::Image {
                ui.selectable_value(&mut self.paint.tool, Tool::Picker, "Picker")
                    .on_hover_text("I: take the index shown under the pointer");
                ui.separator();
                let index = self.paint.index as usize;
                if let Some([red, green, blue, _]) = colors.get(index) {
                    let (rect, _) = ui.allocate_exact_size(Vec2::splat(18f32), Sense::hover());
                    ui.painter().rect_filled(rect, 2f32, Color32::from_rgb(*red, *green, *blue));
                }
                ui.menu_button(format!("{index} · {}", get_range_name(index)), |ui| {
                    ui.spacing_mut().item_spacing = Vec2::ZERO;
                    for (row, chunk) in colors.chunks(16).enumerate() {
                        ui.horizontal(|ui| {
                            for (column, [red, green, blue, _]) in chunk.iter().enumerate() {
                                let position = row * 16 + column;
                                let (rect, response) = ui.allocate_exact_size(Vec2::splat(16f32), Sense::click());
                                ui.painter().rect_filled(rect, 0f32, Color32::from_rgb(*red, *green, *blue));
                                if position == index {
                                    ui.painter().rect_stroke(rect, 0f32, Stroke::new(2f32, Color32::WHITE), egui::StrokeKind::Inside);
                                }
                                if response.on_hover_text(format!("{position} · {}", get_range_name(position))).clicked() {
                                    self.paint.index = position as u8;
                                    self.paint.tool = Tool::Pencil;
                                    ui.close();
                                }
                            }
                        });
                    }
                });
            }
            ui.separator();
            egui::ComboBox::from_id_salt("paint view")
                .selected_text(match &self.paint.view {
                    Some(view) => format!("show: {view}"),
                    None => "show: layer".to_string(),
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.paint.view, None, "layer over its reference");
                    for view in views {
                        let label = format!("result of {view}");
                        ui.selectable_value(&mut self.paint.view, Some(view), label);
                    }
                })
                .response
                .on_hover_text("paint while watching a result the layer feeds");
        });
    }

    fn show_preview_toolbar(&mut self, ui: &mut egui::Ui, node: &str, width: usize, height: usize) {
        let is_image = matches!(
            self.session.get_result(node),
            Some(Ok(value)) if matches!(value.as_ref(), Value::Image(_))
        );
        // Masks of the same size can be drawn over an image
        let masks: Vec<String> = self
            .order
            .iter()
            .filter(|other| {
                self.textures
                    .get(*other)
                    .is_some_and(|textures| {
                        textures.overlay.is_some() && textures.width == width && textures.height == height
                    })
            })
            .cloned()
            .collect();
        // Wraps onto more rows in a narrow window instead of running under
        // the side panels
        ui.horizontal_wrapped(|ui| {
            self.show_pin_button(ui, node);
            self.image_view.show_controls(ui);
            if is_image {
                ui.separator();
                egui::ComboBox::from_id_salt("overlay")
                    .selected_text(match &self.overlay {
                        Some(mask) => format!("mask: {mask}"),
                        None => "no mask overlay".to_string(),
                    })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.overlay, None, "no mask overlay");
                        for mask in masks {
                            let label = mask.clone();
                            ui.selectable_value(&mut self.overlay, Some(mask), label);
                        }
                    });
            }
        });
    }

    fn show_inspector(&mut self, ui: &mut egui::Ui) {
        let (Some(pipeline), Some(node)) = (&self.pipeline, self.selected.clone()) else {
            return;
        };
        let Some(op) = pipeline.nodes.get(&node) else {
            return;
        };
        let mut name = node.clone();
        let renamed = ui
            .horizontal(|ui| {
                let renamed = ui.push_id(&node, |ui| editor::edit_path(ui, "name", &mut name)).inner;
                ui.weak(op.get_name());
                renamed
            })
            .inner;
        if let Some(problem) = &self.rename_problem {
            ui.colored_label(ERROR_COLOR, problem);
        }
        if renamed {
            self.rename_node(&node, &name);
            return;
        }
        let Some(pipeline) = &self.pipeline else {
            return;
        };
        let Some(op) = pipeline.nodes.get(&node) else {
            return;
        };
        let other_nodes = |kind: Kind| -> Vec<&str> {
            pipeline
                .nodes
                .iter()
                .filter(|(name, other)| **name != node && other.get_output_kind() == kind)
                .map(|(name, _)| name.as_str())
                .collect()
        };
        let palette = self.session.get_palette();
        let choices = Choices {
            images: other_nodes(Kind::Image),
            masks: other_nodes(Kind::Mask),
            ranges: palette
                .map(|palette| {
                    let ranges = palette.get_range_set();
                    ranges
                        .get_range_ids()
                        .map(|range| ranges.get_range_name(range).to_string())
                        .collect()
                })
                .unwrap_or_default(),
            colors: palette.map(|palette| palette.get_rgba8_colors()).unwrap_or_default(),
            base_dir: &self.base_dir,
            params: pipeline.params.keys().cloned().collect(),
        };
        let mut edited = op.clone();
        // Ids of the form's widgets depend on the node, so state such as a
        // half-typed path does not move to another node
        let changed = ui.push_id(&node, |ui| editor::edit_op(ui, &mut edited, &choices)).inner;
        if changed && edited != *op {
            self.apply_change(&format!("settings {node}"), |pipeline| {
                pipeline.nodes[node.as_str()] = edited;
            });
        }
        ui.separator();
        self.show_output_settings(ui, &node);
        ui.separator();
        // The pixel under the pointer, of whichever node the preview shows
        if let Some(shown) = self.get_shown_node() {
            if shown != node {
                ui.weak(format!("in {shown}:"));
            }
            self.show_pixel(ui, &shown);
        }
    }

    /// Whether and where the node is written by Run and Batch
    fn show_output_settings(&mut self, ui: &mut egui::Ui, node: &str) {
        let Some(pipeline) = &self.pipeline else {
            return;
        };
        let output = pipeline.outputs.get(node).cloned();
        let mut enabled = output.is_some();
        if ui.checkbox(&mut enabled, "write to a file").changed() {
            self.apply_graph_action(GraphAction::ToggleOutput(node.to_string()));
            return;
        }
        let Some(output) = output else {
            return;
        };
        let mut path = output.get_path().to_string();
        let mut format = match &output {
            Output::Path(_) => OutputFormat::Auto,
            Output::Detailed { format, .. } => *format,
        };
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.label("path");
            changed |= ui.push_id(node, |ui| editor::edit_path(ui, "output", &mut path)).inner;
        });
        ui.horizontal(|ui| {
            ui.label("format");
            for (value, label) in [
                (OutputFormat::Auto, "auto"),
                (OutputFormat::Indexed, "indexed"),
                (OutputFormat::Rgba, "RGBA"),
            ] {
                changed |= ui.selectable_value(&mut format, value, label).changed();
            }
        })
        .response
        .on_hover_text("auto: indexed PNG unless the image has transparency");
        if changed {
            let output = match format {
                OutputFormat::Auto => Output::Path(path),
                format => Output::Detailed { path, format },
            };
            self.apply_change(&format!("output {node}"), |pipeline| {
                pipeline.outputs.insert(node.to_string(), output);
            });
        }
    }

    fn show_graph(&mut self, ui: &mut egui::Ui) {
        let Some(pipeline) = &self.pipeline else {
            return;
        };
        let nodes: HashMap<String, NodeState> = pipeline
            .nodes
            .keys()
            .map(|node| {
                let state = match (self.session.get_result(node), self.textures.get(node)) {
                    (Some(Ok(_)), Some(textures)) => NodeState::Ready {
                        texture: textures.view.id(),
                        width: textures.width,
                        height: textures.height,
                    },
                    (Some(Err(NodeError::Failed(problem))), _) => NodeState::Failed(problem.clone()),
                    (Some(Err(error @ (NodeError::Unconnected { .. } | NodeError::MissingParam { .. }))), _) => {
                        NodeState::Waiting(Some(error.to_string()))
                    }
                    _ => NodeState::Waiting(None),
                };
                (node.clone(), state)
            })
            .collect();
        let marked = Marked {
            selected: self.selected.as_deref(),
            pinned: self.pinned.as_deref(),
        };
        let actions = graph::show_graph(ui, &mut self.graph, pipeline, &nodes, marked);
        for action in actions {
            self.apply_graph_action(action);
        }
    }

    fn show_pixel(&self, ui: &mut egui::Ui, node: &str) {
        let Some((x, y)) = self.hovered else {
            ui.weak("point at a pixel to inspect it");
            return;
        };
        ui.label(format!("pixel {x}, {y}"));
        let Some(Ok(value)) = self.session.get_result(node) else {
            return;
        };
        match value.as_ref() {
            Value::Image(image) => {
                let pixel = image.get_pixels()[y * image.get_width() + x];
                let index = pixel.get_index().get_position();
                if let Some(palette) = self.session.get_palette() {
                    let [red, green, blue, _] = palette.get_rgba8_colors()[index];
                    ui.horizontal(|ui| {
                        let (rect, _) = ui.allocate_exact_size(Vec2::splat(24f32), Sense::hover());
                        ui.painter().rect_filled(rect, 2f32, Color32::from_rgb(red, green, blue));
                        ui.vertical(|ui| {
                            ui.strong(format!("index {index}"));
                            ui.label(format!("#{red:02x}{green:02x}{blue:02x}"));
                        });
                    });
                    let range = palette.get_range_set().get_range_name(pixel.get_range());
                    egui::Grid::new("pixel").num_columns(2).show(ui, |ui| {
                        ui.label("range");
                        ui.strong(range.to_string());
                        ui.end_row();
                        ui.label("real lightness");
                        ui.strong(format!("{:.2}", pixel.get_real_lightness()));
                        ui.end_row();
                        ui.label("alpha");
                        ui.strong(format!("{:.2}", pixel.get_alpha()));
                        ui.end_row();
                    });
                }
            }
            Value::Mask(mask) => {
                let set = mask.get_values()[y * mask.get_width() + x];
                ui.strong(if set { "set" } else { "not set" });
            }
        }
        if let Some(mask) = &self.overlay
            && let Some(Ok(value)) = self.session.get_result(mask)
            && let Value::Mask(mask_value) = value.as_ref()
            && mask_value.get_width() > x
            && mask_value.get_height() > y
        {
            let set = mask_value.get_values()[y * mask_value.get_width() + x];
            ui.label(format!("mask {mask}: {}", if set { "set" } else { "not set" }));
        }
    }
}

/// A file dialog opening where `current` points, or at `base_dir`
fn create_dialog(current: &str, base_dir: &Path) -> rfd::FileDialog {
    let current = base_dir.join(current);
    let directory = match current.is_dir() {
        true => current,
        false => current
            .parent()
            .filter(|parent| parent.is_dir())
            .map(Path::to_path_buf)
            .unwrap_or_else(|| base_dir.to_path_buf()),
    };
    rfd::FileDialog::new().set_directory(directory)
}

/// File and folder buttons filling `value`; returns whether it changed
fn show_path_pickers(ui: &mut egui::Ui, value: &mut String, base_dir: &Path) -> bool {
    let picked = match (ui.button("File…").clicked(), ui.button("Folder…").clicked()) {
        (true, _) => create_dialog(value, base_dir).pick_file(),
        (_, true) => create_dialog(value, base_dir).pick_folder(),
        _ => None,
    };
    match picked {
        Some(path) => {
            *value = editor::get_relative_path(&path, base_dir);
            true
        }
        None => false,
    }
}

fn paint_texture(painter: &egui::Painter, texture: &TextureHandle, rect: Rect) {
    let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1f32, 1f32));
    painter.image(texture.id(), rect, uv, Color32::WHITE);
}

/// Shows transparency
pub fn paint_checkerboard(painter: &egui::Painter, rect: Rect) {
    const CELL: f32 = 8f32;
    painter.rect_filled(rect, 0f32, Color32::from_gray(90));
    let visible = rect.intersect(painter.clip_rect());
    let first_column = ((visible.min.x - rect.min.x) / CELL).floor() as i64;
    let first_row = ((visible.min.y - rect.min.y) / CELL).floor() as i64;
    let columns = (visible.width() / CELL).ceil() as i64 + 1;
    let rows = (visible.height() / CELL).ceil() as i64 + 1;
    for row in first_row..first_row + rows {
        for column in first_column..first_column + columns {
            if (row + column) % 2 == 0 {
                continue;
            }
            let min = rect.min + Vec2::new(column as f32 * CELL, row as f32 * CELL);
            let cell = Rect::from_min_size(min, Vec2::splat(CELL)).intersect(rect);
            painter.rect_filled(cell, 0f32, Color32::from_gray(120));
        }
    }
}

impl Document {
    pub fn logic(&mut self, ctx: &egui::Context) {
        self.handle_shortcuts(ctx);
        self.poll(ctx);
        self.update_title(ctx);
        // Keep polling files while idle
        ctx.request_repaint_after(POLL_INTERVAL);
    }

    pub fn show(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("header").show(ui, |ui| self.show_header(ui));
        egui::Panel::left("nodes")
            .resizable(true)
            .default_size(280f32)
            .show(ui, |ui| self.show_nodes(ui));
        egui::Panel::right("inspector")
            .resizable(true)
            .default_size(300f32)
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.show_inspector(ui));
            });
        egui::CentralPanel::default().show(ui, |ui| {
            if self.view == View::Graph && self.show_pane {
                egui::Panel::right("pane")
                    .resizable(true)
                    .default_size(360f32)
                    .show(ui, |ui| self.show_pane(ui));
            }
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.view, View::Graph, "Graph");
                ui.selectable_value(&mut self.view, View::Preview, "Preview");
                if self.view == View::Graph {
                    ui.separator();
                    if ui.button("Fit").clicked() {
                        self.graph.fit();
                    }
                    ui.checkbox(&mut self.show_pane, "Preview pane");
                    ui.weak("right-click to add · drag ports to connect · Delete removes · P pins · double-click previews");
                }
            });
            match self.view {
                View::Graph => self.show_graph(ui),
                View::Preview => self.show_preview(ui),
            }
        });
    }
}
