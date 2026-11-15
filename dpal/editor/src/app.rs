//! Window state: the palette and its ranges, loaded from files, edited, and
//! reloaded when they change on disk

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use dpal::LoadedImage;
use dpal::color_palette::{PaletteConstructionError, PaletteError, RangeDefinition, RangeSet};
use eframe::egui::{self, Color32, Key, KeyboardShortcut, Modifiers};

const POLL_INTERVAL: Duration = Duration::from_millis(250);
pub const ERROR_COLOR: Color32 = Color32::from_rgb(230, 90, 90);
/// Columns of the palette grid
pub const COLUMNS: usize = 16;
const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const UNDO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Z);
const REDO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::Z);
const REDO_Y: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Y);
const TOOLS: [(Tool, Key, &str, &str); 4] = [
    (Tool::Select, Key::V, "Select", "click a color to select its range; Ctrl+click to compare"),
    (
        Tool::Core,
        Key::C,
        "Core",
        "paint colors into the selected range's core, taking them from any other core",
    ),
    (
        Tool::Extend,
        Key::E,
        "Extend",
        "paint colors as darker or lighter extensions of the selected range, by their lightness against its core",
    ),
    (Tool::Erase, Key::X, "Erase", "remove colors from the selected range"),
];

/// One palette color as shown
pub struct Swatch {
    pub color: Color32,
    /// Perceived lightness, as dpal quantises by it
    pub lightness: f32,
}

/// How an index belongs to a range
#[derive(Clone, Copy, PartialEq)]
pub enum Role {
    Core,
    Darker,
    Lighter,
}

/// What the grid does with the pointer
#[derive(Clone, Copy, PartialEq)]
pub enum Tool {
    Select,
    Core,
    Extend,
    Erase,
}

/// What a view hands back: the hovered index, a range picked by a click
/// and indices painted with a tool
#[derive(Default)]
pub struct Interaction {
    pub hovered: Option<usize>,
    pub picked: Option<Pick>,
    pub painted: Vec<usize>,
    /// A button is held over the grid with a painting tool
    pub stroke: bool,
    /// Painting with the secondary button, which erases
    pub erase: bool,
}

pub enum Pick {
    Select(usize),
    /// Ctrl+click: add the range to the chart, or remove it
    Compare(usize),
}

/// Everything the views read
pub struct Model {
    pub swatches: Vec<Swatch>,
    pub definitions: Vec<RangeDefinition>,
    /// Ranges whose core colors contain each index; exactly one when valid
    pub owners: Vec<Vec<usize>>,
    pub selected: Option<usize>,
    pub compared: BTreeSet<usize>,
    pub tool: Tool,
    pub show_lightness: bool,
    pub show_indices: bool,
    pub dim_extensions: bool,
}

impl Model {
    pub fn get_role(&self, range: usize, index: usize) -> Option<Role> {
        let definition = &self.definitions[range];
        if definition.core.contains(&index) {
            Some(Role::Core)
        } else if definition.darker.contains(&index) {
            Some(Role::Darker)
        } else if definition.lighter.contains(&index) {
            Some(Role::Lighter)
        } else {
            None
        }
    }

    /// Members of the range inside the palette, darkest first; ties in
    /// index order, as dpal orders them
    pub fn get_members_by_lightness(&self, range: usize) -> Vec<usize> {
        let mut members: Vec<usize> = self.definitions[range]
            .get_members()
            .into_iter()
            .filter(|index| *index < self.swatches.len())
            .collect();
        members.sort_by(|a, b| {
            self.swatches[*a]
                .lightness
                .total_cmp(&self.swatches[*b].lightness)
                .then(a.cmp(b))
        });
        members
    }

    /// The color drawn for a member: extensions faded towards the
    /// background when asked, the core never
    pub fn get_shown_color(&self, range: usize, index: usize, background: Color32) -> Color32 {
        let color = self.swatches[index].color;
        match (self.dim_extensions, self.get_role(range, index)) {
            (true, Some(Role::Darker | Role::Lighter)) => color.lerp_to_gamma(background, 0.6),
            _ => color,
        }
    }

    /// Text over a color: dark on light colors, light on dark ones, faded
    pub fn get_text_color(&self, index: usize) -> Color32 {
        match self.swatches[index].lightness > 60f32 {
            true => Color32::from_black_alpha(150),
            false => Color32::from_white_alpha(150),
        }
    }

    /// The color's index, lightness and value, and the ranges it is in
    pub fn describe(&self, index: usize) -> (String, String) {
        let swatch = &self.swatches[index];
        let [red, green, blue, _] = swatch.color.to_array();
        let ranges: Vec<String> = (0..self.definitions.len())
            .filter_map(|range| {
                let role = match self.get_role(range, index)? {
                    Role::Core => "",
                    Role::Darker => " (darker)",
                    Role::Lighter => " (lighter)",
                };
                Some(format!("{}{role}", self.definitions[range].name))
            })
            .collect();
        (
            format!("index {index} · lightness {:.1} · #{red:02x}{green:02x}{blue:02x}", swatch.lightness),
            match ranges.is_empty() {
                true => "in no range".to_string(),
                false => format!("in {}", ranges.join(", ")),
            },
        )
    }

    /// Mean lightness of the range's core colors, which splits its
    /// extensions into darker and lighter ones
    fn get_core_lightness(&self, range: usize) -> f32 {
        let core: Vec<f32> = self.definitions[range]
            .core
            .iter()
            .filter_map(|index| self.swatches.get(*index))
            .map(|swatch| swatch.lightness)
            .collect();
        match core.is_empty() {
            true => 50f32,
            false => core.iter().sum::<f32>() / core.len() as f32,
        }
    }

    /// Applies a painting tool to one index of `range`
    fn apply_tool(&mut self, tool: Tool, range: usize, index: usize) {
        let remove = |indices: &mut Vec<usize>| indices.retain(|other| *other != index);
        let insert = |indices: &mut Vec<usize>| {
            if let Err(position) = indices.binary_search(&index) {
                indices.insert(position, index);
            }
        };
        match tool {
            Tool::Select => (),
            Tool::Core => {
                for definition in &mut self.definitions {
                    remove(&mut definition.core);
                }
                let definition = &mut self.definitions[range];
                remove(&mut definition.darker);
                remove(&mut definition.lighter);
                insert(&mut definition.core);
            }
            // The range's own core colors stay as they are, so a stroke
            // across them does not leave them without a range
            Tool::Extend if self.definitions[range].core.contains(&index) => (),
            Tool::Extend => {
                let darker = self.swatches[index].lightness < self.get_core_lightness(range);
                let definition = &mut self.definitions[range];
                remove(&mut definition.darker);
                remove(&mut definition.lighter);
                insert(match darker {
                    true => &mut definition.darker,
                    false => &mut definition.lighter,
                });
            }
            Tool::Erase => {
                let definition = &mut self.definitions[range];
                remove(&mut definition.core);
                remove(&mut definition.darker);
                remove(&mut definition.lighter);
            }
        }
    }

    /// Keeps the selected and compared ranges among the definitions
    fn fix_selection(&mut self) {
        let count = self.definitions.len();
        if self.selected.is_some_and(|range| range >= count) {
            self.selected = count.checked_sub(1);
        }
        self.compared.retain(|range| *range < count);
        if self.selected.is_none() && count > 0 {
            self.selected = Some(0);
        }
    }

    /// Follows ranges to their new positions; `None` drops them
    fn move_selection(&mut self, get_position: impl Fn(usize) -> Option<usize>) {
        self.selected = self.selected.and_then(&get_position);
        self.compared = self.compared.iter().filter_map(|range| get_position(*range)).collect();
        self.fix_selection();
    }
}

fn get_modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|metadata| metadata.modified()).ok()
}

/// A file the window shows, watched for changes
#[derive(Default)]
struct Watched {
    path: Option<PathBuf>,
    modified: Option<SystemTime>,
    /// Why the file could not be read or written
    problem: Option<String>,
}

impl Watched {
    fn get_name(&self) -> String {
        self.path
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| "none".to_string())
    }
}

/// What waits for unsaved edits to be saved or discarded
enum Pending {
    Close,
    Open(PathBuf),
    New,
    Reload,
}

pub struct App {
    palette: Watched,
    ranges: Watched,
    model: Model,
    /// The definitions as last loaded or saved
    saved: Vec<RangeDefinition>,
    undo: Vec<Vec<RangeDefinition>>,
    redo: Vec<Vec<RangeDefinition>>,
    /// The definitions before the stroke being painted
    stroke_start: Option<Vec<RangeDefinition>>,
    /// The name being typed for the selected range
    name_buffer: Option<(usize, String)>,
    /// Problems dpal finds in the definitions
    problems: Vec<String>,
    /// Problems of the file as read which were corrected on reading and go
    /// away when it is saved
    file_problems: Vec<String>,
    /// The ranges file changed on disk while there were unsaved edits
    changed_on_disk: bool,
    pending: Option<Pending>,
    closing: bool,
    /// The window title last set
    title: String,
    hovered: Option<usize>,
    last_poll: Instant,
}

impl App {
    pub fn new(palette: Option<PathBuf>, ranges: Option<PathBuf>) -> Self {
        let mut app = App {
            palette: Watched::default(),
            ranges: Watched::default(),
            model: Model {
                swatches: vec![],
                definitions: vec![],
                owners: vec![],
                selected: None,
                compared: BTreeSet::new(),
                tool: Tool::Select,
                show_lightness: true,
                show_indices: false,
                dim_extensions: false,
            },
            saved: vec![],
            undo: vec![],
            redo: vec![],
            stroke_start: None,
            name_buffer: None,
            problems: vec![],
            file_problems: vec![],
            changed_on_disk: false,
            pending: None,
            closing: false,
            title: String::new(),
            hovered: None,
            last_poll: Instant::now(),
        };
        app.palette.path = palette.map(|path| std::path::absolute(&path).unwrap_or(path));
        app.ranges.path = ranges.map(|path| std::path::absolute(&path).unwrap_or(path));
        app.load_palette();
        app.load_ranges();
        app
    }

    fn is_dirty(&self) -> bool {
        self.model.definitions != self.saved
    }

    fn load_palette(&mut self) {
        let Some(path) = self.palette.path.clone() else {
            return;
        };
        self.palette.modified = get_modified(&path);
        match LoadedImage::load(&path) {
            Ok(image) => {
                self.model.swatches = image
                    .get_colors()
                    .into_iter()
                    .map(|color| {
                        let [red, green, blue, alpha] = color.get_rgba8();
                        Swatch {
                            color: Color32::from_rgba_unmultiplied(red, green, blue, alpha),
                            lightness: color.get_perceived_lightness(),
                        }
                    })
                    .collect();
                self.palette.problem = None;
            }
            Err(error) => self.palette.problem = Some(error.to_string()),
        }
        self.check_ranges();
        self.check_file();
    }

    fn load_ranges(&mut self) {
        let Some(path) = self.ranges.path.clone() else {
            return;
        };
        self.ranges.modified = get_modified(&path);
        match RangeDefinition::load_all(&path) {
            Ok(definitions) => {
                self.model.definitions = definitions;
                self.ranges.problem = None;
            }
            Err(error) => {
                self.model.definitions = vec![];
                self.ranges.problem = Some(error.to_string());
            }
        }
        self.saved = self.model.definitions.clone();
        self.undo.clear();
        self.redo.clear();
        self.name_buffer = None;
        self.changed_on_disk = false;
        self.model.fix_selection();
        self.check_ranges();
        self.check_file();
    }

    /// Starts definitions with no ranges and no file
    fn create_ranges(&mut self) {
        self.ranges = Watched::default();
        self.model.definitions = vec![];
        self.saved = vec![];
        self.undo.clear();
        self.redo.clear();
        self.name_buffer = None;
        self.changed_on_disk = false;
        self.model.selected = None;
        self.model.compared.clear();
        self.check_ranges();
        self.file_problems.clear();
    }

    /// Saves to the ranges file, asking for one when there is none; false
    /// when nothing was saved
    fn save(&mut self, choose: bool) -> bool {
        let path = match (&self.ranges.path, choose) {
            (Some(path), false) => path.clone(),
            _ => {
                let mut dialog = rfd::FileDialog::new().add_filter("ranges", &["ranges"]);
                if let Some(path) = &self.ranges.path {
                    dialog = dialog.set_file_name(self.ranges.get_name());
                    if let Some(directory) = path.parent() {
                        dialog = dialog.set_directory(directory);
                    }
                }
                match dialog.save_file() {
                    Some(path) => path,
                    None => return false,
                }
            }
        };
        self.commit_name();
        match RangeDefinition::save_all(&self.model.definitions, &path) {
            Ok(()) => {
                self.ranges.modified = get_modified(&path);
                self.ranges.path = Some(path);
                self.ranges.problem = None;
                self.saved = self.model.definitions.clone();
                self.changed_on_disk = false;
                self.file_problems.clear();
                true
            }
            Err(error) => {
                self.ranges.problem = Some(format!("could not save {}: {error}", path.display()));
                false
            }
        }
    }

    /// Updates the owners of each index and the problems dpal reports
    fn check_ranges(&mut self) {
        let len = self.model.swatches.len();
        self.model.owners = vec![vec![]; len];
        for (range, definition) in self.model.definitions.iter().enumerate() {
            for index in definition.core.iter().filter(|index| **index < len) {
                self.model.owners[*index].push(range);
            }
        }
        self.problems = match len {
            0 => vec![],
            _ => get_problems(RangeSet::create_from_definitions(&self.model.definitions, len)),
        };
    }

    /// Problems of the file which reading it leniently hid
    fn check_file(&mut self) {
        let len = self.model.swatches.len();
        self.file_problems = match (&self.ranges.path, len) {
            (Some(path), 1..) if self.ranges.problem.is_none() && !self.is_dirty() => {
                get_problems(RangeSet::load(path, len))
                    .into_iter()
                    .filter(|problem| !self.problems.contains(problem))
                    .collect()
            }
            _ => vec![],
        };
    }

    /// Changes the definitions as one step that can be undone
    fn edit(&mut self, change: impl FnOnce(&mut Model)) {
        let before = self.model.definitions.clone();
        change(&mut self.model);
        self.record(before);
    }

    fn record(&mut self, before: Vec<RangeDefinition>) {
        if before != self.model.definitions {
            self.undo.push(before);
            self.redo.clear();
            self.model.fix_selection();
            self.check_ranges();
        }
    }

    fn apply_history(&mut self, redo: bool) {
        self.commit_name();
        let (from, to) = match redo {
            true => (&mut self.redo, &mut self.undo),
            false => (&mut self.undo, &mut self.redo),
        };
        if let Some(definitions) = from.pop() {
            to.push(std::mem::replace(&mut self.model.definitions, definitions));
            self.name_buffer = None;
            self.model.fix_selection();
            self.check_ranges();
        }
    }

    /// Applies the name typed for a range
    fn commit_name(&mut self) {
        let Some((range, name)) = self.name_buffer.take() else {
            return;
        };
        let Some(old) = self.model.definitions.get(range).map(|definition| definition.name.clone()) else {
            return;
        };
        if name == old || name.is_empty() {
            return;
        }
        self.edit(|model| {
            model.definitions[range].name = name.clone();
            // Ranges that darken into this one follow it
            for definition in &mut model.definitions {
                if definition.dark_name.as_deref() == Some(old.as_str()) {
                    definition.dark_name = Some(name.clone());
                }
            }
        });
    }

    /// Reloads files changed by another program, keeping unsaved edits
    fn poll(&mut self) {
        if self.last_poll.elapsed() < POLL_INTERVAL {
            return;
        }
        self.last_poll = Instant::now();
        let changed = |watched: &Watched| {
            watched
                .path
                .as_deref()
                .is_some_and(|path| get_modified(path) != watched.modified)
        };
        if changed(&self.palette) {
            self.load_palette();
        }
        if changed(&self.ranges) {
            match self.is_dirty() {
                true => {
                    self.ranges.modified = self.ranges.path.as_deref().and_then(get_modified);
                    self.changed_on_disk = true;
                }
                false => self.load_ranges(),
            }
        }
    }

    /// Runs an action that would lose unsaved edits, asking first
    fn request(&mut self, pending: Pending) {
        match self.is_dirty() {
            true => self.pending = Some(pending),
            false => self.run(pending),
        }
    }

    fn run(&mut self, pending: Pending) {
        match pending {
            Pending::Close => self.closing = true,
            Pending::Open(path) => {
                self.ranges.path = Some(path);
                self.load_ranges();
            }
            Pending::New => self.create_ranges(),
            Pending::Reload => self.load_ranges(),
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.input_mut(|input| input.consume_shortcut(&SAVE)) {
            self.save(false);
        }
        // While typing, the text field undoes its own edits
        if !ctx.egui_wants_keyboard_input() {
            if ctx.input_mut(|input| input.consume_shortcut(&REDO) || input.consume_shortcut(&REDO_Y)) {
                self.apply_history(true);
            } else if ctx.input_mut(|input| input.consume_shortcut(&UNDO)) {
                self.apply_history(false);
            }
            for (tool, key, _, _) in TOOLS {
                if ctx.input_mut(|input| input.consume_key(Modifiers::NONE, key)) {
                    self.model.tool = tool;
                }
            }
        }
    }

    fn show_top(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui.button(format!("Palette: {}", self.palette.get_name())).clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("image", &["png", "bmp", "gif", "tga"])
                    .pick_file()
            {
                self.palette.path = Some(path);
                self.load_palette();
            }
            let dirty = match self.is_dirty() {
                true => " *",
                false => "",
            };
            if ui.button(format!("Ranges: {}{dirty}", self.ranges.get_name())).clicked()
                && let Some(path) = rfd::FileDialog::new().add_filter("ranges", &["ranges"]).pick_file()
            {
                self.request(Pending::Open(path));
            }
            if ui.button("New").on_hover_text("start range definitions from nothing").clicked() {
                self.request(Pending::New);
            }
            if ui
                .add_enabled(self.is_dirty() || self.ranges.path.is_none(), egui::Button::new("Save"))
                .on_hover_text("Ctrl+S")
                .clicked()
            {
                self.save(false);
            }
            if ui.button("Save as…").clicked() {
                self.save(true);
            }
            if ui
                .add_enabled(!self.undo.is_empty(), egui::Button::new("Undo"))
                .on_hover_text("Ctrl+Z")
                .clicked()
            {
                self.apply_history(false);
            }
            if ui
                .add_enabled(!self.redo.is_empty(), egui::Button::new("Redo"))
                .on_hover_text("Ctrl+Shift+Z")
                .clicked()
            {
                self.apply_history(true);
            }
            ui.separator();
            for (tool, key, name, description) in TOOLS {
                ui.selectable_value(&mut self.model.tool, tool, name)
                    .on_hover_text(format!("{description} ({key:?}); right button erases"));
            }
            ui.separator();
            ui.checkbox(&mut self.model.show_lightness, "Lightness")
                .on_hover_text("print each color's perceived lightness over it");
            ui.checkbox(&mut self.model.show_indices, "Indices");
            ui.checkbox(&mut self.model.dim_extensions, "Dim extensions")
                .on_hover_text("fade the darker and lighter extensions of a range in its strip");
        });
        for problem in [&self.palette.problem, &self.ranges.problem].into_iter().flatten() {
            ui.colored_label(ERROR_COLOR, problem);
        }
        if self.changed_on_disk {
            ui.horizontal(|ui| {
                ui.colored_label(
                    ERROR_COLOR,
                    format!("{} changed on disk; your unsaved edits are kept", self.ranges.get_name()),
                );
                if ui.button("Reload from disk").clicked() {
                    self.request(Pending::Reload);
                }
            });
        }
    }

    fn show_side(&mut self, ui: &mut egui::Ui, interaction: &mut Interaction) {
        if self.model.swatches.is_empty() {
            ui.weak("Open a palette image.");
            return;
        }
        merge(interaction, crate::grid::show_grid(ui, &self.model));
        ui.add_space(6f32);
        self.show_hovered(ui);
        ui.separator();
        self.show_range(ui);
        ui.separator();
        egui::ScrollArea::vertical().show(ui, |ui| {
            match (self.problems.is_empty(), self.model.definitions.is_empty()) {
                (_, true) => {
                    ui.weak("No ranges: open range definitions or add a range.");
                }
                (true, false) => {
                    ui.label("Ranges are valid: every index belongs to exactly one range.");
                }
                (false, false) => {
                    ui.colored_label(ERROR_COLOR, format!("{} problems", self.problems.len()));
                    for problem in &self.problems {
                        ui.colored_label(ERROR_COLOR, problem);
                    }
                }
            }
            if !self.file_problems.is_empty() {
                ui.add_space(6f32);
                ui.label("In the file, corrected on reading and fixed when saved:");
                for problem in &self.file_problems {
                    ui.weak(problem);
                }
            }
        });
    }

    /// The hovered color, in a box of fixed height so that what follows
    /// stays in place however many ranges the color is in
    fn show_hovered(&self, ui: &mut egui::Ui) {
        let row = ui.text_style_height(&egui::TextStyle::Body) + ui.spacing().item_spacing.y;
        let (rect, _) = ui.allocate_exact_size(egui::Vec2::new(ui.available_width(), row * 3f32), egui::Sense::hover());
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
            ui.set_clip_rect(rect.intersect(ui.clip_rect()));
            match self.hovered {
                Some(index) => {
                    let (details, ranges) = self.model.describe(index);
                    ui.add(egui::Label::new(details).truncate());
                    ui.add(egui::Label::new(ranges).wrap());
                }
                None => {
                    ui.weak("point at a color to inspect it");
                }
            }
        });
    }

    /// The selected range's name, dark range and place among the ranges
    fn show_range(&mut self, ui: &mut egui::Ui) {
        let count = self.model.definitions.len();
        ui.horizontal(|ui| {
            if ui.button("Add range").clicked() {
                let names: Vec<&str> = self.model.definitions.iter().map(|definition| definition.name.as_str()).collect();
                let name = (1..)
                    .map(|number| format!("Range{number}"))
                    .find(|name| !names.contains(&name.as_str()))
                    .unwrap_or_default();
                let position = self.model.selected.map_or(count, |range| range + 1);
                self.commit_name();
                self.edit(|model| {
                    model.definitions.insert(position, RangeDefinition { name, ..Default::default() });
                    model.move_selection(|range| Some(range + usize::from(range >= position)));
                    model.selected = Some(position);
                });
                self.model.tool = Tool::Core;
            }
            let Some(range) = self.model.selected else {
                return;
            };
            if ui.button("Remove").clicked() {
                self.commit_name();
                self.edit(|model| {
                    model.definitions.remove(range);
                    model.move_selection(|other| match other.cmp(&range) {
                        std::cmp::Ordering::Less => Some(other),
                        std::cmp::Ordering::Equal => None,
                        std::cmp::Ordering::Greater => Some(other - 1),
                    });
                    model.selected = Some(range.min(model.definitions.len().saturating_sub(1)));
                    model.fix_selection();
                });
            }
            for (label, target) in [("Up", range.checked_sub(1)), ("Down", Some(range + 1).filter(|target| *target < count))] {
                if ui.add_enabled(target.is_some(), egui::Button::new(label)).clicked()
                    && let Some(target) = target
                {
                    self.commit_name();
                    self.edit(|model| {
                        model.definitions.swap(range, target);
                        model.move_selection(|other| match other {
                            _ if other == range => Some(target),
                            _ if other == target => Some(range),
                            _ => Some(other),
                        });
                    });
                }
            }
        });
        let Some(range) = self.model.selected.filter(|range| *range < self.model.definitions.len()) else {
            return;
        };
        egui::Grid::new("range").num_columns(2).show(ui, |ui| {
            ui.label("Name");
            if self.name_buffer.as_ref().is_none_or(|(buffered, _)| *buffered != range) {
                self.commit_name();
                self.name_buffer = Some((range, self.model.definitions[range].name.clone()));
            }
            if let Some((_, name)) = &mut self.name_buffer {
                let response = ui.text_edit_singleline(name);
                if response.lost_focus() {
                    self.commit_name();
                }
            }
            ui.end_row();

            ui.label("Dark range").on_hover_text("the range this one darkens into instead of the global dark range");
            let current = self.model.definitions[range].dark_name.clone();
            let mut chosen = current.clone();
            egui::ComboBox::from_id_salt("dark range")
                .selected_text(current.as_deref().unwrap_or("none"))
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut chosen, None, "none");
                    for definition in &self.model.definitions {
                        ui.selectable_value(&mut chosen, Some(definition.name.clone()), &definition.name);
                    }
                });
            if chosen != current {
                self.edit(|model| model.definitions[range].dark_name = chosen);
            }
            ui.end_row();

            let definition = &self.model.definitions[range];
            ui.label("Colors");
            ui.label(format!(
                "{} core · {} darker · {} lighter",
                definition.core.len(),
                definition.darker.len(),
                definition.lighter.len()
            ));
            ui.end_row();
        });
    }

    fn apply(&mut self, interaction: Interaction) {
        self.hovered = interaction.hovered;
        match interaction.picked {
            Some(Pick::Select(range)) => self.model.selected = Some(range),
            Some(Pick::Compare(range)) if !self.model.compared.remove(&range) => {
                self.model.compared.insert(range);
            }
            Some(Pick::Compare(_)) => (),
            None => (),
        }
        // A stroke is one step to undo
        if interaction.stroke && self.stroke_start.is_none() {
            self.commit_name();
            self.stroke_start = Some(self.model.definitions.clone());
        }
        if let Some(range) = self.model.selected.filter(|_| !interaction.painted.is_empty()) {
            let tool = match interaction.erase {
                true => Tool::Erase,
                false => self.model.tool,
            };
            for index in interaction.painted {
                self.model.apply_tool(tool, range, index);
            }
            self.check_ranges();
        }
        if !interaction.stroke
            && let Some(before) = self.stroke_start.take()
        {
            self.record(before);
        }
    }

    /// Asks what to do with unsaved edits before closing or replacing them
    fn show_pending(&mut self, ctx: &egui::Context) {
        if self.pending.is_none() {
            return;
        }
        let mut choice = None;
        egui::Modal::new(egui::Id::unique("unsaved")).show(ctx, |ui| {
            ui.label(format!("{} has unsaved edits.", self.ranges.get_name()));
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() {
                    choice = Some(true);
                }
                if ui.button("Discard").clicked() {
                    choice = Some(false);
                }
                if ui.button("Cancel").clicked() {
                    self.pending = None;
                }
            });
        });
        let saved = match choice {
            Some(true) => self.save(false),
            Some(false) => true,
            None => false,
        };
        if saved && let Some(pending) = self.pending.take() {
            self.run(pending);
            if self.closing {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}

fn get_problems(checked: Result<RangeSet, PaletteConstructionError>) -> Vec<String> {
    match checked {
        Ok(_) => vec![],
        Err(PaletteConstructionError::InvalidDefinition { problems }) => problems,
        Err(error) => vec![PaletteError::from(error).to_string()],
    }
}

fn merge(into: &mut Interaction, from: Interaction) {
    into.hovered = into.hovered.or(from.hovered);
    if from.picked.is_some() {
        into.picked = from.picked;
    }
    into.painted.extend(from.painted);
    into.stroke |= from.stroke;
    into.erase |= from.erase;
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        if ctx.input(|input| input.viewport().close_requested()) && !self.closing && self.is_dirty() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.pending = Some(Pending::Close);
        }
        if self.pending.is_none() {
            self.handle_shortcuts(ctx);
        }
        let title = format!(
            "dpal editor · {}{}",
            self.ranges.get_name(),
            match self.is_dirty() {
                true => " *",
                false => "",
            }
        );
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        ctx.request_repaint_after(POLL_INTERVAL);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let mut interaction = Interaction::default();
        egui::Panel::top("top").show(ui, |ui| self.show_top(ui));
        egui::Panel::left("palette")
            .resizable(true)
            .default_size(560f32)
            .show(ui, |ui| self.show_side(ui, &mut interaction));
        egui::CentralPanel::default().show(ui, |ui| {
            if self.model.definitions.is_empty() || self.model.swatches.is_empty() {
                return;
            }
            egui::Panel::bottom("chart")
                .resizable(true)
                .default_size(340f32)
                .show(ui, |ui| merge(&mut interaction, crate::chart::show_chart(ui, &self.model)));
            merge(&mut interaction, crate::strips::show_strips(ui, &self.model));
        });
        self.apply(interaction);
        let ctx = ui.ctx().clone();
        self.show_pending(&ctx);
    }
}
