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
use pal_flow::batch::{check_batch_paths, list_files};
use pal_flow::pipeline::{
    create_setting, Expanded, GroupFile, Kind, Layer, NodeError, NodeFragment, NodeResult, Op, Output, OutputFormat, PaintKind,
    Pipeline, Session, Txt, Value,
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

const GROUP: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::G);
const SELECT_ALL: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::A);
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
    /// A group file as edited, by absolute path
    Group { path: PathBuf, group: Box<GroupFile> },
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
    /// Nodes of the expanded pipeline in evaluation order while the
    /// structure is valid
    order: Vec<String>,
    /// The pipeline with its groups expanded, as evaluated
    expansion: Option<Expanded>,
    /// Group files the expansion read, with their stamps
    group_stamps: Vec<(PathBuf, Option<FileStamp>)>,
    /// Group files opened for editing, by absolute path: as edited and as
    /// in the file
    groups: HashMap<PathBuf, (GroupFile, GroupFile)>,
    /// Group nodes entered, outermost first, with their group files
    entered: Vec<(String, PathBuf)>,
    /// The innermost entered group as a pipeline, which the views show
    /// instead of the pipeline
    group_view: Option<Pipeline>,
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
    /// The node the inspector shows, the one clicked last
    selected: Option<String>,
    /// Other selected nodes, which move, copy and delete with it
    also_selected: Vec<String>,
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
    /// The pixel under the pointer, and the node whose result it is in
    hovered: Option<(String, usize, usize)>,
    last_poll: Option<Instant>,
    title: String,
    /// Result of the last Run: a summary or a problem
    run_message: Option<Result<String, String>>,
    batch_param: String,
    batch_directory: String,
    batch: Option<BatchJob>,
}

impl Document {
    pub fn get_pipeline_path(&self) -> &Path {
        &self.pipeline_path
    }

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
            expansion: None,
            group_stamps: vec![],
            groups: HashMap::new(),
            entered: vec![],
            group_view: None,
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
            also_selected: vec![],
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
        self.pipeline != self.saved
            || self.layers.values().any(|edited| edited.dirty)
            || self.groups.values().any(|(edited, saved)| edited != saved)
    }

    fn get_stamp(&self) -> Option<(Option<SystemTime>, u64)> {
        get_file_stamp(&self.pipeline_path)
    }

    /// Full name of the innermost entered group node, empty outside groups
    fn get_prefix(&self) -> String {
        self.entered.iter().map(|(node, _)| node.as_str()).collect::<Vec<_>>().join("/")
    }

    /// Directory the paths of the nodes shown are relative to
    fn get_level_dir(&self) -> PathBuf {
        match self.entered.last() {
            Some((_, path)) => path.parent().map(Path::to_path_buf).unwrap_or_default(),
            None => self.base_dir.clone(),
        }
    }

    /// The node of the expanded pipeline that a node shown stands for: a
    /// group node's first output, an Input node's connection
    fn get_expanded_name(&self, node: &str) -> String {
        let full = match self.entered.is_empty() {
            true => node.to_string(),
            false => format!("{}/{node}", self.get_prefix()),
        };
        match &self.expansion {
            Some(expansion) => expansion.resolve(&full),
            None => full,
        }
    }

    fn get_result(&self, node: &str) -> Option<&NodeResult> {
        self.session.get_result(&self.get_expanded_name(node))
    }

    /// A group file as edited, read from disk when not opened yet
    fn get_group(&mut self, path: &Path) -> Result<&mut (GroupFile, GroupFile), String> {
        if !self.groups.contains_key(path) {
            let group = GroupFile::load(path)?;
            self.groups.insert(path.to_path_buf(), (group.clone(), group));
        }
        Ok(self.groups.get_mut(path).expect("inserted above"))
    }

    /// Expands the groups with their edits, checks the structure, and
    /// updates the group shown
    fn update_expansion(&mut self) {
        let Some(pipeline) = &mut self.pipeline else {
            return;
        };
        let overrides: HashMap<PathBuf, GroupFile> =
            self.groups.iter().map(|(path, (edited, _))| (path.clone(), edited.clone())).collect();
        match pipeline.expand_groups_with(&self.base_dir, &overrides) {
            Ok(expansion) => {
                pipeline.set_group_shapes(&expansion.shapes, "");
                // Every node is shown, not only those the outputs need
                let nodes: Vec<String> = expansion.pipeline.nodes.keys().cloned().collect();
                match expansion.pipeline.check_structure(&nodes) {
                    Ok(structure) => {
                        self.order = structure.order;
                        self.problems.clear();
                    }
                    Err(problems) => {
                        self.order = vec![];
                        self.problems = problems;
                    }
                }
                self.group_stamps = expansion.files.iter().map(|path| (path.clone(), get_file_stamp(path))).collect();
                self.expansion = Some(expansion);
            }
            Err(problems) => {
                self.order = vec![];
                self.problems = problems;
            }
        }
        self.update_group_view();
        // Evaluate on the next frame instead of waiting
        self.last_poll = None;
    }

    /// Rebuilds the pipeline view of the innermost entered group
    fn update_group_view(&mut self) {
        self.group_view = None;
        let Some((_, path)) = self.entered.last().cloned() else {
            return;
        };
        let Some(pipeline) = &self.pipeline else {
            return;
        };
        let (palette, params) = (pipeline.palette.clone(), pipeline.params.clone());
        let group = match self.get_group(&path) {
            Ok((group, _)) => group.clone(),
            Err(problem) => {
                self.problems = vec![problem];
                return;
            }
        };
        let mut view = Pipeline {
            palette,
            params,
            nodes: group.nodes,
            outputs: group.outputs.into_iter().map(|output| (output, Output::Path(String::new()))).collect(),
            layout: group.layout,
            collapsed: group.collapsed,
        };
        if let Some(expansion) = &self.expansion {
            view.set_group_shapes(&expansion.shapes, &self.get_prefix());
        }
        self.group_view = Some(view);
    }

    /// Keeps the selection, pin and overlay among the nodes shown
    fn fix_selection(&mut self) {
        let Some(view) = self.group_view.as_ref().or(self.pipeline.as_ref()) else {
            return;
        };
        let exists = |node: &String| view.nodes.contains_key(node);
        let selected = self.selected.clone().filter(exists);
        let also: Vec<String> = self.also_selected.iter().filter(|node| exists(node)).cloned().collect();
        let pinned = self.pinned.clone().filter(exists);
        let overlay = self.overlay.clone().filter(exists);
        let fallback = match self.entered.is_empty() {
            true => view.outputs.keys().next().or(view.nodes.keys().last()).cloned(),
            false => None,
        };
        self.selected = selected.or(fallback);
        self.also_selected = also.into_iter().filter(|node| Some(node) != self.selected.as_ref()).collect();
        self.pinned = pinned;
        self.overlay = overlay;
    }

    /// Shows the nodes of a group node of the view, to edit its group file
    fn enter_group(&mut self, node: &str) {
        let Some(Op::Group { path, .. }) = self.group_view.as_ref().or(self.pipeline.as_ref()).and_then(|view| view.nodes.get(node)) else {
            return;
        };
        let file = get_normalized(&self.get_level_dir().join(path));
        if let Err(problem) = self.get_group(&file) {
            self.save_problem = Some(problem);
            return;
        }
        self.entered.push((node.to_string(), file));
        self.select_only(None);
        self.pinned = None;
        self.overlay = None;
        self.view = View::Graph;
        self.graph.fit();
        self.update_group_view();
    }

    /// Goes back out to `depth` entered groups, 0 being the pipeline,
    /// selecting the group node left
    fn leave_group(&mut self, depth: usize) {
        if depth >= self.entered.len() {
            return;
        }
        let left = self.entered[depth].0.clone();
        self.entered.truncate(depth);
        self.pinned = None;
        self.overlay = None;
        self.update_group_view();
        self.select_only(Some(left));
        self.graph.fit();
    }

    /// Reloads the pipeline file when it changed and re-evaluates; the
    /// session itself notices changed images, maps and palette files
    fn poll(&mut self, ctx: &egui::Context) {
        if self.last_poll.is_some_and(|last| last.elapsed() < POLL_INTERVAL) {
            return;
        }
        self.last_poll = Some(Instant::now());
        self.reload_if_changed();
        self.reload_groups_if_changed();
        self.evaluate(ctx);
    }

    /// Reads group files changed by another program again; group files
    /// with unsaved edits keep them
    fn reload_groups_if_changed(&mut self) {
        let changed: Vec<PathBuf> = self
            .group_stamps
            .iter()
            .filter(|(path, stamp)| get_file_stamp(path) != *stamp)
            .map(|(path, _)| path.clone())
            .collect();
        if changed.is_empty() {
            return;
        }
        for path in changed {
            match self.groups.get(&path) {
                Some((edited, saved)) if edited != saved => self.external_change = true,
                _ => match GroupFile::load(&path) {
                    Ok(group) if self.groups.contains_key(&path) => {
                        self.groups.insert(path, (group.clone(), group));
                    }
                    _ => {
                        self.groups.remove(&path);
                    }
                },
            }
        }
        self.update_expansion();
        self.fix_selection();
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
        self.pipeline = Some(pipeline);
        // Entered groups the pipeline no longer has are left
        let mut depth = 0;
        let mut nodes = self.pipeline.as_ref().map(|pipeline| pipeline.nodes.clone()).unwrap_or_default();
        while let Some((node, path)) = self.entered.get(depth) {
            match nodes.get(node) {
                Some(Op::Group { .. }) => {
                    nodes = self.groups.get(path).map(|(group, _)| group.nodes.clone()).unwrap_or_default();
                    depth += 1;
                }
                _ => break,
            }
        }
        self.entered.truncate(depth);
        self.update_expansion();
        self.fix_selection();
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
        let Some(expansion) = &self.expansion else {
            return;
        };
        self.session.set_params(params);
        match self.session.evaluate(&expansion.pipeline, &self.order) {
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
        if let Some((_, path)) = self.entered.last().cloned() {
            self.apply_group_change(key, &path, change);
            return;
        }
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

    /// `apply_change` for the entered group: the change is made to the
    /// group's view and kept in its group file as edited
    fn apply_group_change(&mut self, key: &str, path: &Path, change: impl FnOnce(&mut Pipeline)) {
        let Some(current) = self.group_view.clone() else {
            return;
        };
        let mut edited = current.clone();
        change(&mut edited);
        if edited == current {
            return;
        }
        let Ok((group, _)) = self.get_group(path) else {
            return;
        };
        let before = group.clone();
        // Outputs keep their order; new ones go last
        let mut outputs: Vec<String> =
            before.outputs.iter().filter(|output| edited.outputs.contains_key(*output)).cloned().collect();
        let added: Vec<String> = edited.outputs.keys().filter(|output| !outputs.contains(output)).cloned().collect();
        outputs.extend(added);
        *group = GroupFile {
            nodes: edited.nodes,
            outputs,
            settings: before.settings.clone(),
            layout: edited.layout,
            collapsed: edited.collapsed,
        };
        let coalesce = self
            .last_edit
            .as_ref()
            .is_some_and(|(last, time)| last == key && time.elapsed() < UNDO_COALESCE);
        if !coalesce {
            self.undo.push(UndoStep::Group {
                path: path.to_path_buf(),
                group: Box::new(before),
            });
        }
        self.redo.clear();
        self.last_edit = Some((key.to_string(), Instant::now()));
        self.update_expansion();
        self.fix_selection();
    }

    fn apply_graph_action(&mut self, action: GraphAction) {
        match action {
            GraphAction::Select(node) => self.select_only(Some(node)),
            GraphAction::ToggleSelect(node) => self.toggle_selected(node),
            GraphAction::SelectBox(nodes) => {
                for node in nodes {
                    if !self.get_selection().contains(&node) {
                        self.toggle_selected(node);
                    }
                }
            }
            GraphAction::ClearSelection => self.select_only(None),
            GraphAction::Open(node) => {
                // A pin stays, shown beside the node opened
                self.select_only(Some(node));
                self.view = View::Preview;
            }
            GraphAction::TogglePin(node) => self.toggle_pin(node),
            GraphAction::ToggleCollapse(node) => self.toggle_collapse(&node),
            GraphAction::Move(moves) => {
                let key: Vec<&str> = moves.iter().map(|(node, _)| node.as_str()).collect();
                self.apply_change(&format!("move {}", key.join(" ")), |pipeline| {
                    for (node, position) in moves {
                        pipeline.layout.insert(node, position);
                    }
                });
            }
            GraphAction::Connect {
                node,
                field,
                source,
                kind,
            } => self.apply_change("connect", |pipeline| {
                if let Some(op) = pipeline.nodes.get_mut(&node) {
                    // A number overrides a setting, keeping its value
                    match kind {
                        Kind::Number => op.set_number_input(&field, &source),
                        _ => op.set_input(&field, &source),
                    };
                }
            }),
            GraphAction::Disconnect { node, field } => self.apply_change("disconnect", |pipeline| {
                if let Some(op) = pipeline.nodes.get_mut(&node) {
                    op.remove_input(&field);
                }
            }),
            GraphAction::Add {
                type_name,
                position,
            } => self.add_node(type_name, position),
            GraphAction::Duplicate(node) => {
                let nodes = self.get_acted_on(&node);
                if let Some(fragment) = self.group_view.as_ref().or(self.pipeline.as_ref()).map(|pipeline| pipeline.create_fragment(&nodes)) {
                    self.paste_fragment(&fragment, (30, 30));
                }
            }
            GraphAction::Delete(node) => {
                let nodes = self.get_acted_on(&node);
                self.delete_nodes(&nodes);
            }
            GraphAction::Enter(node) => self.enter_group(&node),
            GraphAction::Ungroup(node) => self.ungroup_node(&node),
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
        let Some(mut op) = Op::create(type_name, "", "", &range) else {
            return;
        };
        match &mut op {
            Op::Input { .. } if self.entered.is_empty() => {
                self.save_problem = Some("Input nodes belong in groups: enter a group to add one".to_string());
                return;
            }
            // A group node needs its file from the start
            Op::Group { path, .. } => {
                let dir = self.get_level_dir();
                let Some(file) = rfd::FileDialog::new().set_directory(&dir).add_filter("group", &["ron"]).pick_file() else {
                    return;
                };
                *path = get_relative_path_string(&file, &dir);
            }
            _ => (),
        }
        let base = match &op {
            Op::Group { path, .. } => Path::new(path.as_str())
                .file_stem()
                .map(|stem| stem.to_string_lossy().to_string())
                .unwrap_or_else(|| "group".to_string()),
            _ => type_name.to_lowercase(),
        };
        let mut added = None;
        self.apply_change("add", |pipeline| {
            let name = pipeline.add_node(&base, op, position);
            // A layer per texture when there is an input to name it after
            if let Some(Op::Paint { path, .. }) = pipeline.nodes.get_mut(&name) {
                let params: Vec<String> = pipeline.params.keys().cloned().collect();
                let per = params.iter().any(|param| param == "input").then_some("input");
                *path = Txt::Value(editor::create_layer_path(&format!("paint/{name}.png"), &params, per));
            }
            added = Some(name);
        });
        self.select_only(added);
    }

    fn delete_nodes(&mut self, nodes: &[String]) {
        self.apply_change("delete", |pipeline| {
            for node in nodes {
                pipeline.remove_node(node);
            }
        });
        if self.selected.as_ref().is_some_and(|selected| nodes.contains(selected)) {
            self.selected = None;
        }
        self.also_selected.retain(|node| !nodes.contains(node));
        if self.pinned.as_ref().is_some_and(|pinned| nodes.contains(pinned)) {
            self.pinned = None;
        }
    }

    /// Replaces a group node of the view by copies of its group's nodes
    fn ungroup_node(&mut self, node: &str) {
        let Some(Op::Group { path, .. }) = self.group_view.as_ref().or(self.pipeline.as_ref()).and_then(|view| view.nodes.get(node)) else {
            return;
        };
        let dir = self.get_level_dir();
        let file = get_normalized(&dir.join(path));
        let group = match self.get_group(&file) {
            Ok((group, _)) => group.clone(),
            Err(problem) => {
                self.save_problem = Some(problem);
                return;
            }
        };
        let mut result = Ok(vec![]);
        self.apply_change("ungroup", |pipeline| result = pipeline.ungroup(node, &group, &dir, &file));
        match result {
            Ok(added) => {
                let mut added = added.into_iter();
                self.select_only(added.next());
                self.also_selected.extend(added);
            }
            Err(problem) => self.save_problem = Some(problem),
        }
    }

    /// Moves the selected nodes into a new group file, chosen in a dialog,
    /// with a group node in their place
    fn group_selection(&mut self) {
        let nodes = self.get_selection();
        if nodes.is_empty() {
            return;
        }
        let dir = self.get_level_dir();
        let suggested = dir.join("groups");
        let Some(file) = rfd::FileDialog::new()
            .set_directory(if suggested.is_dir() { &suggested } else { &dir })
            .set_file_name("group.ron")
            .add_filter("group", &["ron"])
            .save_file()
        else {
            return;
        };
        let file = get_normalized(&std::path::absolute(&file).unwrap_or(file));
        let name = file
            .file_stem()
            .map(|stem| stem.to_string_lossy().replace('/', "_"))
            .unwrap_or_else(|| "group".to_string());
        let Some(mut edited) = self.group_view.as_ref().or(self.pipeline.as_ref()).cloned() else {
            return;
        };
        let (instance, group) = match edited.create_group(&nodes, &name, &dir, &file) {
            Ok(created) => created,
            Err(problem) => {
                self.save_problem = Some(problem);
                return;
            }
        };
        // The group file is written at once, so the group node can read it
        let written = group.create_text().and_then(|text| {
            if let Some(parent) = file.parent() {
                std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
            }
            std::fs::write(&file, text).map_err(|error| format!("cannot write {}: {error}", file.display()))
        });
        if let Err(problem) = written {
            self.save_problem = Some(problem);
            return;
        }
        self.groups.insert(file, (group.clone(), group));
        self.apply_change("group", |pipeline| *pipeline = edited);
        self.select_only(Some(instance));
    }

    /// Every selected node, the one the inspector shows first
    fn get_selection(&self) -> Vec<String> {
        self.selected.iter().chain(&self.also_selected).cloned().collect()
    }

    /// The selection when `node` is in it, otherwise `node` alone, as a
    /// node's context menu acts on them
    fn get_acted_on(&self, node: &str) -> Vec<String> {
        let selection = self.get_selection();
        match selection.iter().any(|selected| selected == node) {
            true => selection,
            false => vec![node.to_string()],
        }
    }

    fn select_only(&mut self, node: Option<String>) {
        self.selected = node;
        self.also_selected.clear();
    }

    /// Adds a node to the selection, showing it in the inspector, or takes
    /// it out
    fn toggle_selected(&mut self, node: String) {
        if self.selected.as_ref() == Some(&node) {
            self.selected = self.also_selected.pop();
        } else if let Some(position) = self.also_selected.iter().position(|other| *other == node) {
            self.also_selected.remove(position);
        } else {
            if let Some(previous) = self.selected.take() {
                self.also_selected.push(previous);
            }
            self.selected = Some(node);
        }
    }

    /// The selected nodes as clipboard text
    fn copy_selection(&self, ctx: &egui::Context) {
        let (Some(pipeline), false) = (self.group_view.as_ref().or(self.pipeline.as_ref()), self.get_selection().is_empty()) else {
            return;
        };
        if let Ok(text) = pipeline.create_fragment(&self.get_selection()).create_text() {
            ctx.copy_text(text);
        }
    }

    /// Adds copied nodes, moved by `offset`, and selects them
    fn paste_fragment(&mut self, fragment: &NodeFragment, offset: (i32, i32)) {
        let mut added = vec![];
        self.apply_change("paste", |pipeline| added = pipeline.paste_fragment(fragment, offset));
        let mut added = added.into_iter();
        self.select_only(added.next());
        self.also_selected.extend(added);
    }

    /// Pastes clipboard text holding copied nodes: at the pointer when it
    /// is over the graph, otherwise beside the originals
    fn paste_text(&mut self, text: &str) {
        let Some(fragment) = NodeFragment::parse(text) else {
            return;
        };
        let corner = fragment.layout.values().copied().reduce(|(x, y), (other_x, other_y)| (x.min(other_x), y.min(other_y)));
        let offset = match (self.graph.get_pointer(), corner) {
            (Some((x, y)), Some((left, top))) => (x - left, y - top),
            _ => (30, 30),
        };
        self.paste_fragment(&fragment, offset);
    }

    fn toggle_collapse(&mut self, node: &str) {
        self.apply_change(&format!("collapse {node}"), |pipeline| {
            let collapsed = pipeline.is_collapsed(node);
            pipeline.set_collapsed(node, !collapsed);
        });
    }

    /// Collapses the selected nodes, or expands them when all are
    /// collapsed
    fn collapse_selection(&mut self) {
        let nodes = self.get_selection();
        let Some(pipeline) = self.group_view.as_ref().or(self.pipeline.as_ref()) else {
            return;
        };
        let collapse = nodes.iter().any(|node| !pipeline.is_collapsed(node));
        self.apply_change("collapse selection", |pipeline| {
            for node in &nodes {
                pipeline.set_collapsed(node, collapse);
            }
        });
    }

    /// Collapses every node, or expands every node
    fn set_all_collapsed(&mut self, collapsed: bool) {
        self.apply_change("collapse all", |pipeline| {
            let nodes: Vec<String> = pipeline.nodes.keys().cloned().collect();
            for node in nodes {
                pipeline.set_collapsed(&node, collapsed);
            }
        });
    }

    fn toggle_pin(&mut self, node: String) {
        self.pinned = match self.pinned.as_ref() == Some(&node) {
            true => None,
            false => Some(node),
        };
    }

    /// The node the pane beside the graph shows: the pinned one,
    /// otherwise the selected
    fn get_shown_node(&self) -> Option<String> {
        self.pinned.clone().or_else(|| self.selected.clone())
    }

    /// The node the Preview view shows, painting it if it paints: the
    /// selected one, otherwise the pinned
    fn get_previewed_node(&self) -> Option<String> {
        self.selected.clone().or_else(|| self.pinned.clone())
    }

    /// The pinned node, when the Preview view shows another beside it
    fn get_pinned_beside(&self) -> Option<String> {
        self.pinned.clone().filter(|pinned| self.get_previewed_node().as_ref() != Some(pinned))
    }

    fn rename_node(&mut self, old: &str, new: &str) {
        let mut result = Ok(());
        self.apply_change("rename", |pipeline| result = pipeline.rename_node(old, new));
        match result {
            Ok(()) => {
                self.rename_problem = None;
                // Settings the entered group exposes follow the node
                if let Some((_, path)) = self.entered.last().cloned()
                    && let Some((group, _)) = self.groups.get_mut(&path)
                {
                    for (target, _) in group.settings.values_mut() {
                        if target == old {
                            *target = new.to_string();
                        }
                    }
                    self.update_expansion();
                }
                self.selected = Some(new.to_string());
                for node in &mut self.also_selected {
                    if node == old {
                        *node = new.to_string();
                    }
                }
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
            UndoStep::Group { path, group } => {
                let entry = self.get_group(&path).ok()?;
                let current = std::mem::replace(&mut entry.0, *group);
                self.update_expansion();
                self.fix_selection();
                Some(UndoStep::Group {
                    path,
                    group: Box::new(current),
                })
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
        // Group files with edits
        let result = result.and_then(|()| {
            self.groups
                .iter()
                .filter(|(_, (edited, saved))| edited != saved)
                .try_for_each(|(path, (edited, _))| {
                    edited.create_text().and_then(|text| {
                        std::fs::write(path, text).map_err(|error| format!("cannot write {}: {error}", path.display()))
                    })
                })
        });
        match result {
            Ok(()) => {
                for (path, (edited, saved)) in &mut self.groups {
                    *saved = edited.clone();
                    if let Some(stamp) = self.group_stamps.iter_mut().find(|(stamped, _)| stamped == path) {
                        stamp.1 = get_file_stamp(path);
                    }
                }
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
        let pipeline = &self.expansion.as_ref().ok_or("the pipeline has problems")?.pipeline;
        if pipeline.outputs.is_empty() {
            return Err("the pipeline has no outputs".to_string());
        }
        let mut problems = self.problems.clone();
        problems.extend(pipeline.check_params(&self.get_params(), true));
        for node in pipeline.outputs.keys() {
            match self.get_result(node) {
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
    ) -> Result<(Pipeline, pal_flow::pipeline::Structure, Vec<PathBuf>, HashMap<String, String>), String> {
        let pipeline = self.expansion.as_ref().ok_or("the pipeline has problems")?.pipeline.clone();
        if pipeline.outputs.is_empty() {
            return Err("the pipeline has no outputs".to_string());
        }
        let structure = pipeline
            .check_structure(&[])
            .map_err(|problems| problems.join("; "))?;
        let param = &self.batch_param;
        check_batch_paths(param, pipeline.get_output_path_sources().into_iter())?;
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
        let plain = ctx.input(|input| !input.modifiers.command && !input.modifiers.alt);
        if self.view == View::Graph && ctx.input(|input| input.key_pressed(Key::Delete)) {
            self.delete_nodes(&self.get_selection());
        }
        if self.view == View::Graph {
            if ctx.input_mut(|input| input.consume_shortcut(&GROUP)) {
                self.group_selection();
            }
            if ctx.input_mut(|input| input.consume_shortcut(&SELECT_ALL))
                && let Some(pipeline) = self.group_view.as_ref().or(self.pipeline.as_ref())
            {
                let mut nodes = pipeline.nodes.keys().cloned();
                let first = self.selected.clone().or_else(|| nodes.next());
                self.also_selected = nodes.filter(|node| Some(node) != first.as_ref()).collect();
                self.selected = first;
            }
            // Ctrl+C, Ctrl+X and Ctrl+V, through the system clipboard
            let events = ctx.input(|input| input.events.clone());
            for event in events {
                match event {
                    egui::Event::Copy => self.copy_selection(ctx),
                    egui::Event::Cut => {
                        self.copy_selection(ctx);
                        self.delete_nodes(&self.get_selection());
                    }
                    egui::Event::Paste(text) => self.paste_text(&text),
                    _ => (),
                }
            }
        }
        if self.view == View::Graph
            && plain
            && ctx.input(|input| input.key_pressed(Key::P))
            && let Some(node) = self.selected.clone()
        {
            self.toggle_pin(node);
        }
        if self.view == View::Graph && plain && ctx.input(|input| input.key_pressed(Key::C)) {
            self.collapse_selection();
        }
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        let name = self
            .pipeline_path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default();
        let title = match self.is_dirty() {
            true => format!("• {name} — flow"),
            false => format!("{name} — flow"),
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
            // Numbers and text are shown as text
            Value::Number(_) | Value::Text(_) => {
                self.textures.remove(node);
                return;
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
        let Some(pipeline) = self.group_view.as_ref().or(self.pipeline.as_ref()) else {
            return;
        };
        let mut clicked = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            for node in pipeline.nodes.keys() {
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
            self.select_only(Some(node));
        }
    }

    fn show_thumbnail(&self, ui: &mut egui::Ui, node: &str) {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(THUMBNAIL_SIZE), Sense::hover());
        let Some(textures) = self.textures.get(&self.get_expanded_name(node)) else {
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
        match self.get_result(node) {
            Some(Ok(value)) => {
                let text = match value.as_ref() {
                    Value::Image(image) => format!("{}×{} image", image.get_width(), image.get_height()),
                    Value::Mask(mask) => format!("{}×{} mask", mask.get_width(), mask.get_height()),
                    Value::Number(number) => format!("= {}", format_number(*number)),
                    Value::Text(text) => format!("= \"{text}\""),
                };
                ui.weak(text);
            }
            Some(Err(NodeError::Failed(problem))) => {
                ui.colored_label(ERROR_COLOR, problem);
            }
            Some(Err(NodeError::Blocked { input, .. })) => {
                ui.weak(format!("waiting for \"{input}\""));
            }
            Some(Err(error @ (NodeError::Unconnected { .. } | NodeError::MissingParam { .. } | NodeError::Missing { .. }))) => {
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
        let Some(node) = self.get_previewed_node() else {
            ui.weak("no node selected");
            return;
        };
        if self.image_view_node.as_ref() != Some(&node) {
            self.image_view.request_fit();
            self.image_view_node = Some(node.clone());
        }
        match self.get_result(&node) {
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
        if let Some(Op::Paint { .. }) = self.group_view.as_ref().or(self.pipeline.as_ref()).and_then(|pipeline| pipeline.nodes.get(&node)) {
            self.show_paint_canvas(ui, &node);
            return;
        }
        if let Some(Ok(value)) = self.get_result(&node)
            && let Value::Number(number) = value.as_ref()
        {
            ui.heading(format!("{node} = {}", format_number(*number)));
            return;
        }
        let Some(textures) = self.textures.get(&self.get_expanded_name(&node)) else {
            ui.weak("no result yet");
            return;
        };
        let (width, height) = (textures.width, textures.height);
        self.show_preview_toolbar(ui, &node, width, height);

        let textures = self.textures.get(&self.get_expanded_name(&node)).expect("checked above");
        let overlay_name = self.overlay.as_ref().map(|mask| self.get_expanded_name(mask));
        let overlay = overlay_name
            .as_ref()
            .and_then(|mask| self.textures.get(mask))
            .filter(|mask| mask.width == width && mask.height == height)
            .and_then(|mask| mask.overlay.as_ref());
        let shown: Vec<&TextureHandle> = std::iter::once(&textures.view).chain(overlay).collect();
        if let Some((x, y)) = show_view(ui, &mut self.image_view, width, height, &shown, false, |_, _, _, _| ()) {
            self.hovered = Some((node, x, y));
        }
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

    /// The preview beside the graph, or beside the Preview view for the
    /// pinned node: `node`'s result, without painting
    fn show_pane(&mut self, ui: &mut egui::Ui, node: Option<String>) {
        let Some(node) = node else {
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
        match self.get_result(&node) {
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
        if let Some(Ok(value)) = self.get_result(&node)
            && let Value::Number(number) = value.as_ref()
        {
            ui.heading(format!("{node} = {}", format_number(*number)));
            return;
        }
        let Some(textures) = self.textures.get(&self.get_expanded_name(&node)) else {
            ui.weak("no result yet");
            return;
        };
        let (width, height) = (textures.width, textures.height);
        if let Some((x, y)) = show_view(ui, &mut self.pane_view, width, height, &[&textures.view], false, |_, _, _, _| ()) {
            self.hovered = Some((node, x, y));
        }
    }

    /// The preview of a Paint node: a canvas painting its layer
    fn show_paint_canvas(&mut self, ui: &mut egui::Ui, node: &str) {
        let Some(Op::Paint {
            path, kind, reference, ..
        }) = self
            .expansion
            .as_ref()
            .and_then(|expansion| expansion.pipeline.nodes.get(&self.get_expanded_name(node)))
            .cloned()
        else {
            return;
        };
        let layer_path = match path.get_node() {
            Some(path_node) => self.session.get_text_path(path_node),
            None if path.get_template().is_empty() => {
                ui.weak("Set a layer file in the inspector to paint.");
                return;
            }
            None => self.session.expand_path(path.get_template()),
        };
        let layer_path = match layer_path {
            Ok(layer_path) => layer_path,
            Err(problem) => {
                ui.colored_label(ERROR_COLOR, problem);
                return;
            }
        };
        let Some(textures) = self.textures.get(&self.get_expanded_name(node)) else {
            ui.weak("no result yet");
            return;
        };
        let (width, height) = (textures.width, textures.height);
        self.show_paint_toolbar(ui, node, kind, width, height);

        let same_size = |other: &&Textures| other.width == width && other.height == height;
        let reference = reference.filter(|reference| !reference.is_empty());
        // The Paint node comes from the expanded pipeline, so its reference
        // is already an expanded name; the others are names shown
        let viewed = self
            .paint
            .view
            .clone()
            .map(|view| self.get_expanded_name(&view))
            .filter(|view| self.textures.get(view).is_some_and(|other| same_size(&other)));
        let own = self.get_expanded_name(node);
        let textures = self.textures.get(&own).expect("checked above");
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
        let source = viewed.clone().or(reference.clone()).unwrap_or(own.clone());
        let session = &self.session;
        let pick = |x: usize, y: usize| -> Option<u8> {
            match session.get_result(&source) {
                Some(Ok(value)) => match value.as_ref() {
                    Value::Image(image) => {
                        let pixel = image.get_pixels().get(y * image.get_width() + x)?;
                        (pixel.get_alpha() > 0f32).then(|| pixel.get_index().get_position() as u8)
                    }
                    _ => None,
                },
                _ => None,
            }
        };
        // Fills spread over pixels of one range in what is shown; on the
        // layer alone, over pixels of one value
        let by_range = source != own;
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
                    Value::Number(_) | Value::Text(_) => u64::MAX,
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
        if let Some((x, y)) = hovered {
            self.hovered = Some((node.to_string(), x, y));
        }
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
                self.textures.get(&self.get_expanded_name(other)).is_some_and(|textures| {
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
            self.get_result(node),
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
        let (Some(pipeline), Some(node)) = (self.group_view.as_ref().or(self.pipeline.as_ref()), self.selected.clone()) else {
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
        let Some(pipeline) = self.group_view.as_ref().or(self.pipeline.as_ref()) else {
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
        let level_dir = self.get_level_dir();
        let choices = Choices {
            images: other_nodes(Kind::Image),
            masks: other_nodes(Kind::Mask),
            numbers: other_nodes(Kind::Number),
            texts: other_nodes(Kind::Text),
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
            base_dir: &level_dir,
            params: pipeline.params.keys().cloned().collect(),
        };
        let current = op.clone();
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
        match &current {
            Op::Group { .. } => {
                self.show_group_settings(ui, &node, &current);
                ui.separator();
            }
            Op::Input { .. } => (),
            _ if !self.entered.is_empty() => {
                self.show_exposed_settings(ui, &node, &current);
                ui.separator();
            }
            _ => (),
        }
        // The pixel under the pointer, of whichever node it is over
        match self.hovered.clone() {
            Some((shown, x, y)) => {
                if shown != node {
                    ui.weak(format!("in {shown}:"));
                }
                self.show_pixel(ui, &shown, x, y);
            }
            None => {
                ui.weak("point at a pixel to inspect it");
            }
        }
    }

    /// A group node's buttons, and the settings its group exposes, each
    /// edited as in the node it sets
    fn show_group_settings(&mut self, ui: &mut egui::Ui, node: &str, op: &Op) {
        let Op::Group { path, settings, shape, .. } = op else {
            return;
        };
        let mut enter = false;
        let mut ungroup = false;
        ui.horizontal(|ui| {
            enter = ui.button("Edit group").on_hover_text("show and edit its nodes (double-click it)").clicked();
            ungroup = ui.button("Ungroup").on_hover_text("put copies of its nodes in its place").clicked();
        });
        if enter {
            self.enter_group(node);
            return;
        }
        if ungroup {
            self.ungroup_node(node);
            return;
        }
        let Some(shape) = shape.0.clone() else {
            ui.weak("the group file could not be read");
            return;
        };
        if shape.settings.is_empty() {
            ui.weak("the group exposes no settings; edit the group to expose some");
            return;
        }
        let level_dir = self.get_level_dir();
        let file = get_normalized(&level_dir.join(path));
        let group = match self.get_group(&file) {
            Ok((group, _)) => group.clone(),
            Err(problem) => {
                ui.colored_label(ERROR_COLOR, problem);
                return;
            }
        };
        let palette = self.session.get_palette();
        let choices = Choices {
            images: vec![],
            masks: vec![],
            numbers: vec![],
            texts: vec![],
            ranges: palette
                .map(|palette| {
                    let ranges = palette.get_range_set();
                    ranges.get_range_ids().map(|range| ranges.get_range_name(range).to_string()).collect()
                })
                .unwrap_or_default(),
            colors: palette.map(|palette| palette.get_rgba8_colors()).unwrap_or_default(),
            base_dir: &level_dir,
            params: vec![],
        };
        ui.strong("Settings");
        let mut changes: Vec<(String, Option<String>)> = vec![];
        for (name, target, field) in &shape.settings {
            let Some(inner) = group.nodes.get(target) else {
                continue;
            };
            let value = settings.get(name).map(|value| value.0.clone());
            let effective = value
                .as_ref()
                .and_then(|value| inner.apply_setting(field, value).ok())
                .unwrap_or_else(|| inner.clone());
            ui.push_id(("group setting", name), |ui| {
                ui.horizontal(|ui| {
                    ui.label(name);
                    ui.weak(format!("{target} · {field}"));
                    if value.is_some()
                        && ui.small_button("reset").on_hover_text("use the group file's value").clicked()
                    {
                        changes.push((name.clone(), None));
                    }
                });
                let mut edited = effective.clone();
                let (changed, shown) = editor::edit_op_rows(ui, &mut edited, &choices, Some(field));
                if shown == 0 {
                    // Fields without a form row of their own: as RON
                    let mut text = value.clone().or_else(|| effective.get_setting(field)).unwrap_or_default();
                    if editor::edit_path(ui, "value", &mut text) && inner.apply_setting(field, &text).is_ok() {
                        changes.push((name.clone(), Some(text)));
                    }
                } else if changed && edited != effective {
                    changes.push((name.clone(), get_setting_text(inner, &edited, field)));
                }
            });
        }
        if changes.is_empty() {
            return;
        }
        self.apply_change(&format!("group settings {node}"), |pipeline| {
            if let Some(Op::Group { settings, .. }) = pipeline.nodes.get_mut(node) {
                for (name, value) in changes {
                    match value {
                        Some(value) => {
                            settings.insert(name, create_setting(&value));
                        }
                        None => {
                            settings.shift_remove(&name);
                        }
                    }
                }
            }
        });
    }

    /// In a group: which settings of the node the group exposes, to add
    /// and remove them
    fn show_exposed_settings(&mut self, ui: &mut egui::Ui, node: &str, op: &Op) {
        let Some((_, path)) = self.entered.last().cloned() else {
            return;
        };
        let Some((group, _)) = self.groups.get(&path) else {
            return;
        };
        let exposed: Vec<(String, String)> = group
            .settings
            .iter()
            .filter(|(_, (target, _))| target == node)
            .map(|(name, (_, field))| (name.clone(), field.clone()))
            .collect();
        let taken: Vec<String> = group.settings.keys().cloned().collect();
        ui.strong("Group settings");
        let mut removed = None;
        for (name, field) in &exposed {
            ui.horizontal(|ui| {
                if ui.small_button("✕").on_hover_text("stop exposing it").clicked() {
                    removed = Some(name.clone());
                }
                ui.label(name);
                ui.weak(format!("sets {field}"));
            });
        }
        let fields: Vec<String> = op
            .get_setting_names()
            .into_iter()
            .filter(|field| !exposed.iter().any(|(_, exposed)| exposed == field))
            .collect();
        let choice_id = ui.make_persistent_id(("expose", node));
        let mut chosen = ui
            .data(|data| data.get_temp::<String>(choice_id))
            .filter(|chosen| fields.contains(chosen))
            .or_else(|| fields.first().cloned());
        let mut added = None;
        if let Some(field) = &mut chosen {
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt(("expose field", node))
                    .selected_text(field.as_str())
                    .show_ui(ui, |ui| {
                        for option in &fields {
                            ui.selectable_value(field, option.clone(), option);
                        }
                    });
                if ui
                    .button("Expose")
                    .on_hover_text("let each node using the group set this field")
                    .clicked()
                {
                    let base = field.clone();
                    let name = match taken.contains(&base) {
                        false => base,
                        true => (2..).map(|number| format!("{base}_{number}")).find(|name| !taken.contains(name)).unwrap_or_default(),
                    };
                    added = Some((name, field.clone()));
                }
            });
            ui.data_mut(|data| data.insert_temp(choice_id, field.clone()));
        }
        if removed.is_none() && added.is_none() {
            return;
        }
        self.change_group_settings(&path, |settings| {
            if let Some(name) = removed {
                settings.shift_remove(&name);
            }
            if let Some((name, field)) = added {
                settings.insert(name, (node.to_string(), field));
            }
        });
    }

    /// Changes the settings a group file exposes, as one undo step
    fn change_group_settings(&mut self, path: &Path, change: impl FnOnce(&mut indexmap::IndexMap<String, (String, String)>)) {
        let Ok((group, _)) = self.get_group(path) else {
            return;
        };
        let before = group.clone();
        change(&mut group.settings);
        if *group == before {
            return;
        }
        self.undo.push(UndoStep::Group {
            path: path.to_path_buf(),
            group: Box::new(before),
        });
        self.redo.clear();
        self.last_edit = None;
        self.update_expansion();
    }

    /// Whether and where the node is written by Run and Batch
    fn show_output_settings(&mut self, ui: &mut egui::Ui, node: &str) {
        let Some(pipeline) = self.group_view.as_ref().or(self.pipeline.as_ref()) else {
            return;
        };
        // In a group: whether the node is one of the group's outputs
        if !self.entered.is_empty() {
            let mut enabled = pipeline.outputs.contains_key(node);
            if ui
                .checkbox(&mut enabled, "output of the group")
                .on_hover_text("nodes using the group read it; the first output is the group's own result")
                .changed()
            {
                self.apply_graph_action(GraphAction::ToggleOutput(node.to_string()));
            }
            return;
        }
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
        let mut path_node = output.get_path_node().unwrap_or_default().to_string();
        let mut format = match &output {
            Output::Path(_) => OutputFormat::Auto,
            Output::Detailed { format, .. } => *format,
        };
        // Text nodes can build the path, e.g. from parts of a batch file's
        // name
        let texts: Vec<&str> = pipeline
            .nodes
            .iter()
            .filter(|(_, op)| op.get_output_kind() == Kind::Text)
            .map(|(name, _)| name.as_str())
            .collect();
        let mut changed = false;
        ui.horizontal(|ui| {
            ui.label("path");
            ui.push_id(node, |ui| {
                if path_node.is_empty() {
                    changed |= editor::edit_path(ui, "output", &mut path);
                } else {
                    ui.label(format!("← {path_node}"));
                }
                let label = match path_node.is_empty() {
                    true => "written",
                    false => "from a text node",
                };
                egui::ComboBox::from_id_salt("path source")
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        changed |= ui.selectable_value(&mut path_node, String::new(), "written").changed();
                        for text in &texts {
                            changed |= ui.selectable_value(&mut path_node, text.to_string(), format!("← {text}")).changed();
                        }
                    })
                    .response
                    .on_hover_text("write the path here, or take it from a text node");
            });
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
            // Written in the short form while nothing else is set
            let mut output = Output::Detailed { path: Txt::Value(path), format };
            output.set_path_node(&path_node);
            self.apply_change(&format!("output {node}"), |pipeline| {
                pipeline.outputs.insert(node.to_string(), output);
            });
        }
    }

    fn show_graph(&mut self, ui: &mut egui::Ui) {
        let Some(pipeline) = self.group_view.as_ref().or(self.pipeline.as_ref()) else {
            return;
        };
        let nodes: HashMap<String, NodeState> = pipeline
            .nodes
            .keys()
            .map(|node| {
                let state = match (self.get_result(node), self.textures.get(&self.get_expanded_name(node))) {
                    (Some(Ok(value)), _) if matches!(value.as_ref(), Value::Number(_) | Value::Text(_)) => match value.as_ref() {
                        Value::Number(number) => NodeState::Number(format_number(*number)),
                        Value::Text(text) => NodeState::Number(format!("\"{text}\"")),
                        _ => NodeState::Waiting(None),
                    },
                    (Some(Ok(_)), Some(textures)) => NodeState::Ready {
                        texture: textures.view.id(),
                        width: textures.width,
                        height: textures.height,
                    },
                    (Some(Err(NodeError::Failed(problem))), _) => NodeState::Failed(problem.clone()),
                    (Some(Err(error @ (NodeError::Unconnected { .. } | NodeError::MissingParam { .. } | NodeError::Missing { .. }))), _) => {
                        NodeState::Waiting(Some(error.to_string()))
                    }
                    _ => NodeState::Waiting(None),
                };
                (node.clone(), state)
            })
            .collect();
        let selection = self.get_selection();
        let marked = Marked {
            selected: self.selected.as_deref(),
            selection: &selection,
            pinned: self.pinned.as_deref(),
            in_group: !self.entered.is_empty(),
        };
        let actions = graph::show_graph(ui, &mut self.graph, pipeline, &nodes, marked);
        for action in actions {
            self.apply_graph_action(action);
        }
    }

    fn show_pixel(&self, ui: &mut egui::Ui, node: &str, x: usize, y: usize) {
        ui.label(format!("pixel {x}, {y}"));
        let Some(Ok(value)) = self.get_result(node) else {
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
            Value::Number(_) | Value::Text(_) => (),
        }
        if let Some(mask) = &self.overlay
            && let Some(Ok(value)) = self.get_result(mask)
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
            self.hovered = None;
            // Beside the graph, the shown node; beside the Preview view, the
            // pinned node while another is previewed or painted
            let pane = match self.view {
                View::Graph if self.show_pane => Some(self.get_shown_node()),
                View::Graph => None,
                View::Preview => self.get_pinned_beside().map(Some),
            };
            if let Some(node) = pane {
                egui::Panel::right("pane")
                    .resizable(true)
                    .default_size(360f32)
                    .show(ui, |ui| self.show_pane(ui, node));
            }
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.view, View::Graph, "Graph");
                ui.selectable_value(&mut self.view, View::Preview, "Preview");
                if self.view == View::Graph {
                    ui.separator();
                    if ui.button("Fit").clicked() {
                        self.graph.fit();
                    }
                    if ui.button("Collapse all").clicked() {
                        self.set_all_collapsed(true);
                    }
                    if ui.button("Expand all").clicked() {
                        self.set_all_collapsed(false);
                    }
                    if ui
                        .add_enabled(self.selected.is_some(), egui::Button::new("Group…"))
                        .on_hover_text("move the selected nodes into a new group file (Ctrl+G)")
                        .clicked()
                    {
                        self.group_selection();
                    }
                    ui.checkbox(&mut self.show_pane, "Preview pane");
                    ui.weak("right-click to add · drag ports to connect · Shift+drag selects · Ctrl+C/V copies · Delete removes · P pins · C collapses · double-click previews or enters a group");
                }
            });
            // Where the graph is: the pipeline, or groups entered
            if !self.entered.is_empty() {
                let mut left = None;
                ui.horizontal_wrapped(|ui| {
                    if ui.link("pipeline").clicked() {
                        left = Some(0);
                    }
                    let depth = self.entered.len();
                    for (position, (node, path)) in self.entered.iter().enumerate() {
                        ui.label("›");
                        let file = path.file_name().map(|name| name.to_string_lossy().to_string()).unwrap_or_default();
                        let dirty = self.groups.get(path).is_some_and(|(edited, saved)| edited != saved);
                        let text = format!("{node} ({file}{})", if dirty { " •" } else { "" });
                        match position + 1 < depth {
                            true => {
                                if ui.link(text).clicked() {
                                    left = Some(position + 1);
                                }
                            }
                            false => {
                                ui.strong(text);
                            }
                        }
                    }
                    ui.weak("· editing the group file; previews use this group node's inputs");
                });
                if let Some(depth) = left {
                    self.leave_group(depth);
                }
            }
            match self.view {
                View::Graph => self.show_graph(ui),
                View::Preview => self.show_preview(ui),
            }
        });
    }
}

/// Modification time and length of a file
type FileStamp = (Option<SystemTime>, u64);

fn get_file_stamp(path: &Path) -> Option<FileStamp> {
    std::fs::metadata(path).ok().map(|metadata| (metadata.modified().ok(), metadata.len()))
}

/// The path with `..` steps taken, without reading the disk
fn get_normalized(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::ParentDir if normalized.file_name().is_some() => {
                normalized.pop();
            }
            std::path::Component::CurDir => (),
            component => normalized.push(component),
        }
    }
    normalized
}

/// `path` as seen from `dir`, with forward slashes
fn get_relative_path_string(path: &Path, dir: &Path) -> String {
    let path: Vec<_> = path.components().collect();
    let dir: Vec<_> = dir.components().collect();
    let common = path.iter().zip(&dir).take_while(|(a, b)| a == b).count();
    if common == 0 {
        return path.iter().collect::<PathBuf>().to_string_lossy().replace('\\', "/");
    }
    let parts: Vec<String> = std::iter::repeat_n("..".to_string(), dir.len() - common)
        .chain(path[common..].iter().map(|part| part.as_os_str().to_string_lossy().to_string()))
        .collect();
    parts.join("/")
}

/// The RON of a field of `edited`, to set on `inner`. A field at its
/// default is not written, so its text is looked for among the usual
/// defaults; None when it equals `inner`'s own value
fn get_setting_text(inner: &Op, edited: &Op, field: &str) -> Option<String> {
    if let Some(text) = edited.get_setting(field) {
        return Some(text);
    }
    // Only a field the group file sets needs its default written
    inner.get_setting(field)?;
    ["None", "false", "0", "Linear", "Horizontal", "Image"]
        .into_iter()
        .find(|candidate| inner.apply_setting(field, candidate).is_ok_and(|op| op == *edited))
        .map(str::to_string)
}

/// A number as short as it reads exactly, up to 4 decimals
pub fn format_number(number: f64) -> String {
    let text = format!("{number:.4}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}
