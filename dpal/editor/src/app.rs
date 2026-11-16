//! Window state: files loaded, edited, saved and reloaded when they change
//! on disk, and the history of edits

use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use dpal::LoadedImage;
use dpal::color_palette::{PaletteConstructionError, PaletteError, RangeDefinition, RangeSet};
use dpal::palette_edit::{Operation, PaletteEdit, PaletteFormat, Setting, Step, read_preview_image, save_colors};
use eframe::egui::{self, Color32, Key, KeyboardShortcut, Modifiers};

use crate::model::{Interaction, Mode, Model, Pick, Tool, View};
use crate::preview::Preview;

const POLL_INTERVAL: Duration = Duration::from_millis(250);
pub const ERROR_COLOR: Color32 = Color32::from_rgb(230, 90, 90);
/// Columns of the palette grid
pub const COLUMNS: usize = 16;
const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const UNDO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Z);
const REDO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::Z);
const REDO_Y: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Y);
type ToolEntry = (Tool, Key, &'static str, &'static str);
const SELECT: ToolEntry = (
    Tool::Select,
    Key::V,
    "Select",
    "click a color to select its range; Ctrl+click to compare",
);
const RANGE_TOOLS: [ToolEntry; 4] = [
    SELECT,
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
const COLOR_TOOLS: [ToolEntry; 2] = [
    SELECT,
    (Tool::Weight, Key::W, "Weight", "paint the selected step's weights with the brush"),
];

fn get_modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|metadata| metadata.modified()).ok()
}

/// `path` as seen from `directory`, with forward slashes, so saved files
/// hold no absolute paths
fn get_relative(path: &Path, directory: &Path) -> String {
    let path: Vec<Component> = path.components().collect();
    let directory: Vec<Component> = directory.components().collect();
    let common = path.iter().zip(&directory).take_while(|(a, b)| a == b).count();
    if common == 0 {
        return path.iter().collect::<PathBuf>().to_string_lossy().replace('\\', "/");
    }
    let parts: Vec<String> = std::iter::repeat_n("..".to_string(), directory.len() - common)
        .chain(path[common..].iter().map(|part| part.as_os_str().to_string_lossy().to_string()))
        .collect();
    parts.join("/")
}

fn get_mark(dirty: bool) -> &'static str {
    match dirty {
        true => " *",
        false => "",
    }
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
    OpenRanges(PathBuf),
    NewRanges,
    ReloadRanges,
    OpenEdit(PathBuf),
    NewEdit,
}

impl Pending {
    /// Whether it replaces the ranges, the steps, or both
    fn get_concerns(&self) -> (bool, bool) {
        match self {
            Pending::OpenRanges(_) | Pending::NewRanges | Pending::ReloadRanges => (true, false),
            Pending::NewEdit => (false, true),
            Pending::Close | Pending::OpenEdit(_) => (true, true),
        }
    }
}

/// What undo restores
#[derive(Clone, PartialEq)]
struct Snapshot {
    definitions: Vec<RangeDefinition>,
    steps: Vec<Step>,
}

pub struct App {
    palette: Watched,
    ranges: Watched,
    /// The file of color steps
    edit: Watched,
    /// Where the edited colors are exported
    output: Option<PathBuf>,
    /// The texture or screenshot previewed
    preview_file: Watched,
    preview: Preview,
    show_preview: bool,
    /// The hovered color was pointed at in the preview
    hovered_in_preview: bool,
    palette_size: (usize, usize),
    model: Model,
    /// The definitions as last loaded or saved
    saved_definitions: Vec<RangeDefinition>,
    saved_steps: Vec<Step>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    /// The state before an edit made while a button is held, which becomes
    /// one step to undo when it is released
    gesture: Option<Snapshot>,
    /// Files were loaded this frame, which is no edit to undo
    reset: bool,
    /// The name being typed for the selected range
    name_buffer: Option<(usize, String)>,
    /// Problems dpal finds in the definitions
    problems: Vec<String>,
    /// Problems of the file as read which were corrected on reading and go
    /// away when it is saved
    file_problems: Vec<String>,
    /// The ranges file changed on disk while there were unsaved edits
    changed_on_disk: bool,
    /// The outcome of the last export
    exported: Option<Result<String, String>>,
    pending: Option<Pending>,
    closing: bool,
    /// The window title last set
    title: String,
    hovered: Option<usize>,
    last_poll: Instant,
}

impl App {
    pub fn new(
        palette: Option<PathBuf>,
        ranges: Option<PathBuf>,
        edit: Option<PathBuf>,
        preview: Option<PathBuf>,
    ) -> Self {
        let mut app = App {
            palette: Watched::default(),
            ranges: Watched::default(),
            edit: Watched::default(),
            output: None,
            preview_file: Watched::default(),
            preview: Preview::new(),
            show_preview: preview.is_some(),
            hovered_in_preview: false,
            palette_size: (0, 0),
            model: Model::new(),
            saved_definitions: vec![],
            saved_steps: vec![],
            undo: vec![],
            redo: vec![],
            gesture: None,
            reset: false,
            name_buffer: None,
            problems: vec![],
            file_problems: vec![],
            changed_on_disk: false,
            exported: None,
            pending: None,
            closing: false,
            title: String::new(),
            hovered: None,
            last_poll: Instant::now(),
        };
        let absolute = |path: PathBuf| std::path::absolute(&path).unwrap_or(path);
        app.palette.path = palette.map(absolute);
        app.ranges.path = ranges.map(absolute);
        app.preview_file.path = preview.map(absolute);
        app.load_palette();
        app.load_ranges();
        if let Some(edit) = edit {
            app.open_edit(absolute(edit));
        }
        app
    }

    fn is_ranges_dirty(&self) -> bool {
        self.model.definitions != self.saved_definitions
    }

    fn is_edit_dirty(&self) -> bool {
        self.model.steps != self.saved_steps
    }

    fn get_snapshot(&self) -> Snapshot {
        Snapshot {
            definitions: self.model.definitions.clone(),
            steps: self.model.steps.clone(),
        }
    }

    fn clear_history(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.gesture = None;
        self.reset = true;
    }

    /// After the definitions, steps or view change
    fn update(&mut self) {
        self.model.fix_selection();
        self.model.update_colors();
        let len = self.model.swatches.len();
        self.problems = match len {
            0 => vec![],
            _ => get_problems(RangeSet::create_from_definitions(&self.model.definitions, len)),
        };
    }

    fn load_palette(&mut self) {
        let Some(path) = self.palette.path.clone() else {
            return;
        };
        self.palette.modified = get_modified(&path);
        match LoadedImage::load(&path) {
            Ok(image) => {
                self.palette_size = (image.get_width(), image.get_height());
                self.model.set_source(image.get_colors());
                self.palette.problem = None;
            }
            Err(error) => self.palette.problem = Some(error.to_string()),
        }
        self.update();
        self.check_file();
        // Indices are found against the source colors
        self.load_preview();
    }

    fn load_preview(&mut self) {
        let Some(path) = self.preview_file.path.clone() else {
            return;
        };
        self.preview_file.modified = get_modified(&path);
        match read_preview_image(&path, &self.model.source) {
            Ok(image) => {
                self.preview.set_image(Some(image));
                self.preview_file.problem = None;
            }
            Err(error) => {
                self.preview.set_image(None);
                self.preview_file.problem = Some(error.to_string());
            }
        }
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
        self.saved_definitions = self.model.definitions.clone();
        self.name_buffer = None;
        self.changed_on_disk = false;
        self.clear_history();
        self.update();
        self.check_file();
    }

    /// Starts definitions with no ranges and no file
    fn create_ranges(&mut self) {
        self.ranges = Watched::default();
        self.model.definitions = vec![];
        self.saved_definitions = vec![];
        self.name_buffer = None;
        self.changed_on_disk = false;
        self.model.selected = None;
        self.model.compared.clear();
        self.clear_history();
        self.update();
        self.file_problems.clear();
    }

    /// Asks for a path to save to, starting beside `current`
    fn choose_path(current: Option<&Path>, name: &str, extensions: &[&str]) -> Option<PathBuf> {
        let mut dialog = rfd::FileDialog::new().add_filter(name, extensions);
        if let Some(path) = current {
            if let Some(file_name) = path.file_name() {
                dialog = dialog.set_file_name(file_name.to_string_lossy());
            }
            if let Some(directory) = path.parent() {
                dialog = dialog.set_directory(directory);
            }
        }
        dialog.save_file()
    }

    /// Saves the ranges, asking for a file when there is none; false when
    /// nothing was saved
    fn save_ranges(&mut self, choose: bool) -> bool {
        let path = match (&self.ranges.path, choose) {
            (Some(path), false) => path.clone(),
            (current, _) => match App::choose_path(current.as_deref(), "ranges", &["ranges"]) {
                Some(path) => path,
                None => return false,
            },
        };
        self.commit_name();
        match RangeDefinition::save_all(&self.model.definitions, &path) {
            Ok(()) => {
                self.ranges.modified = get_modified(&path);
                self.ranges.path = Some(path);
                self.ranges.problem = None;
                self.saved_definitions = self.model.definitions.clone();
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

    fn open_edit(&mut self, path: PathBuf) {
        let edit = match PaletteEdit::load(&path) {
            Ok(edit) => edit,
            Err(error) => {
                self.edit.problem = Some(error);
                return;
            }
        };
        let directory = path.parent().map(Path::to_path_buf).unwrap_or_default();
        self.palette.path = Some(directory.join(&edit.palette));
        self.load_palette();
        if let Some(ranges) = &edit.ranges {
            self.ranges.path = Some(directory.join(ranges));
            self.load_ranges();
        }
        self.output = edit.output.as_ref().map(|output| directory.join(output));
        self.model.steps = edit.steps;
        self.model.selected_step = (!self.model.steps.is_empty()).then_some(0);
        self.saved_steps = self.model.steps.clone();
        self.edit.modified = get_modified(&path);
        self.edit.path = Some(path);
        self.edit.problem = None;
        self.exported = None;
        self.model.mode = Mode::Colors;
        self.clear_history();
        self.update();
    }

    fn create_edit(&mut self) {
        self.edit = Watched::default();
        self.output = None;
        self.model.steps.clear();
        self.saved_steps.clear();
        self.model.selected_step = None;
        self.exported = None;
        self.clear_history();
        self.update();
    }

    /// Saves the steps with the files they apply to; false when nothing was
    /// saved
    fn save_edit(&mut self, choose: bool) -> bool {
        let Some(palette) = self.palette.path.clone() else {
            self.edit.problem = Some("open a palette before saving color steps".to_string());
            return false;
        };
        let path = match (&self.edit.path, choose) {
            (Some(path), false) => path.clone(),
            (current, _) => match App::choose_path(current.as_deref(), "palette edit", &["ron"]) {
                Some(path) => path,
                None => return false,
            },
        };
        let directory = path.parent().map(Path::to_path_buf).unwrap_or_default();
        let edit = PaletteEdit {
            palette: get_relative(&palette, &directory),
            ranges: self.ranges.path.as_deref().map(|ranges| get_relative(ranges, &directory)),
            output: self.output.as_deref().map(|output| get_relative(output, &directory)),
            steps: self.model.steps.clone(),
        };
        match edit.save(&path) {
            Ok(()) => {
                self.edit.modified = get_modified(&path);
                self.edit.path = Some(path);
                self.edit.problem = None;
                self.saved_steps = self.model.steps.clone();
                true
            }
            Err(error) => {
                self.edit.problem = Some(format!("could not save: {error}"));
                false
            }
        }
    }

    /// Writes the colors with every step applied
    fn export(&mut self, choose: bool) {
        let path = match (&self.output, choose) {
            (Some(path), false) => path.clone(),
            (current, _) => match App::choose_path(current.as_deref(), "image", &["png"]) {
                Some(path) => path,
                None => return,
            },
        };
        let absolute = |path: &Path| std::path::absolute(path).ok();
        if self.palette.path.as_deref().is_some_and(|palette| absolute(palette) == absolute(&path)) {
            self.exported = Some(Err("the output would replace the source palette; choose another file".to_string()));
            return;
        }
        let (width, height) = self.palette_size;
        self.output = Some(path.clone());
        self.exported = Some(
            save_colors(&self.model.get_result(), PaletteFormat::Png { width, height }, &path)
                .map(|()| format!("exported to {}", path.display()))
                .map_err(|error| error.to_string()),
        );
    }

    /// Saves whatever is open with unsaved edits
    fn save_all(&mut self) {
        if self.is_ranges_dirty() {
            self.save_ranges(false);
        }
        if self.is_edit_dirty() {
            self.save_edit(false);
        }
    }

    /// Problems of the file which reading it leniently hid
    fn check_file(&mut self) {
        let len = self.model.swatches.len();
        self.file_problems = match (&self.ranges.path, len) {
            (Some(path), 1..) if self.ranges.problem.is_none() && !self.is_ranges_dirty() => {
                get_problems(RangeSet::load(path, len))
                    .into_iter()
                    .filter(|problem| !self.problems.contains(problem))
                    .collect()
            }
            _ => vec![],
        };
    }

    fn apply_history(&mut self, redo: bool) {
        self.commit_name();
        let current = self.get_snapshot();
        let (from, to) = match redo {
            true => (&mut self.redo, &mut self.undo),
            false => (&mut self.undo, &mut self.redo),
        };
        if let Some(snapshot) = from.pop() {
            to.push(current);
            self.model.definitions = snapshot.definitions;
            self.model.steps = snapshot.steps;
            self.name_buffer = None;
            self.gesture = None;
            self.update();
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
        self.model.definitions[range].name = name.clone();
        // Ranges that darken into this one, and steps along it, follow it
        for definition in &mut self.model.definitions {
            if definition.dark_name.as_deref() == Some(old.as_str()) {
                definition.dark_name = Some(name.clone());
            }
        }
        for step in &mut self.model.steps {
            rename_along(&mut step.operation, &old, &name);
        }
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
        } else if changed(&self.preview_file) {
            self.load_preview();
        }
        if changed(&self.ranges) {
            match self.is_ranges_dirty() {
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
        let (ranges, steps) = pending.get_concerns();
        match ranges && self.is_ranges_dirty() || steps && self.is_edit_dirty() {
            true => self.pending = Some(pending),
            false => self.run(pending),
        }
    }

    fn run(&mut self, pending: Pending) {
        match pending {
            Pending::Close => self.closing = true,
            Pending::OpenRanges(path) => {
                self.ranges.path = Some(path);
                self.load_ranges();
            }
            Pending::NewRanges => self.create_ranges(),
            Pending::ReloadRanges => self.load_ranges(),
            Pending::OpenEdit(path) => self.open_edit(path),
            Pending::NewEdit => self.create_edit(),
        }
    }

    fn get_tools(&self) -> &'static [ToolEntry] {
        match self.model.mode {
            Mode::Ranges => &RANGE_TOOLS,
            Mode::Colors => &COLOR_TOOLS,
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.input_mut(|input| input.consume_shortcut(&SAVE)) {
            self.save_all();
        }
        // While typing, the text field undoes its own edits
        if !ctx.egui_wants_keyboard_input() {
            if ctx.input_mut(|input| input.consume_shortcut(&REDO) || input.consume_shortcut(&REDO_Y)) {
                self.apply_history(true);
            } else if ctx.input_mut(|input| input.consume_shortcut(&UNDO)) {
                self.apply_history(false);
            }
            for (tool, key, _, _) in self.get_tools() {
                if ctx.input_mut(|input| input.consume_key(Modifiers::NONE, *key)) {
                    self.model.tool = *tool;
                }
            }
        }
    }

    fn show_files(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui.button(format!("Palette: {}", self.palette.get_name())).clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("image", &["png", "bmp", "gif", "tga"])
                    .pick_file()
            {
                self.palette.path = Some(path);
                self.load_palette();
            }
            ui.separator();
            if ui
                .button(format!("Ranges: {}{}", self.ranges.get_name(), get_mark(self.is_ranges_dirty())))
                .on_hover_text("open range definitions")
                .clicked()
                && let Some(path) = rfd::FileDialog::new().add_filter("ranges", &["ranges"]).pick_file()
            {
                self.request(Pending::OpenRanges(path));
            }
            if ui.button("New").on_hover_text("start range definitions from nothing").clicked() {
                self.request(Pending::NewRanges);
            }
            if ui
                .add_enabled(self.is_ranges_dirty() || self.ranges.path.is_none(), egui::Button::new("Save"))
                .clicked()
            {
                self.save_ranges(false);
            }
            if ui.button("Save as…").clicked() {
                self.save_ranges(true);
            }
            if self.model.mode == Mode::Colors {
                ui.separator();
                self.show_edit_files(ui);
            }
        });
    }

    fn show_edit_files(&mut self, ui: &mut egui::Ui) {
        if ui
            .button(format!("Steps: {}{}", self.edit.get_name(), get_mark(self.is_edit_dirty())))
            .on_hover_text("open color steps, with the palette and ranges they apply to")
            .clicked()
            && let Some(path) = rfd::FileDialog::new().add_filter("palette edit", &["ron"]).pick_file()
        {
            self.request(Pending::OpenEdit(path));
        }
        if ui.button("New").on_hover_text("start color steps from nothing").clicked() {
            self.request(Pending::NewEdit);
        }
        if ui
            .add_enabled(self.is_edit_dirty() || self.edit.path.is_none(), egui::Button::new("Save"))
            .clicked()
        {
            self.save_edit(false);
        }
        if ui.button("Save as…").clicked() {
            self.save_edit(true);
        }
        ui.separator();
        let output = self
            .output
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().to_string());
        let label = match &output {
            Some(name) => format!("Export {name}"),
            None => "Export…".to_string(),
        };
        if ui
            .button(label)
            .on_hover_text("write the colors with every step applied as a PNG")
            .clicked()
        {
            self.export(false);
        }
        if output.is_some() && ui.button("Export as…").clicked() {
            self.export(true);
        }
    }

    fn show_controls(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            let mode = self.model.mode;
            ui.selectable_value(&mut self.model.mode, Mode::Ranges, "Ranges");
            ui.selectable_value(&mut self.model.mode, Mode::Colors, "Colors");
            if self.model.mode != mode {
                self.model.tool = Tool::Select;
            }
            ui.separator();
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
            for (tool, key, name, description) in self.get_tools() {
                ui.selectable_value(&mut self.model.tool, *tool, *name)
                    .on_hover_text(format!("{description} ({key:?}); right button erases"));
            }
            ui.separator();
            if self.model.mode == Mode::Colors {
                ui.label("Show");
                ui.selectable_value(&mut self.model.view, View::Source, "Source");
                ui.selectable_value(&mut self.model.view, View::Step, "To step")
                    .on_hover_text("the colors after the selected step");
                ui.selectable_value(&mut self.model.view, View::Result, "Result");
                ui.separator();
            }
            ui.checkbox(&mut self.show_preview, "Preview")
                .on_hover_text("show a texture or screenshot with the colors shown");
            ui.checkbox(&mut self.model.show_lightness, "Lightness")
                .on_hover_text("print each color's perceived lightness over it");
            ui.checkbox(&mut self.model.show_indices, "Indices");
            ui.checkbox(&mut self.model.dim_extensions, "Dim extensions")
                .on_hover_text("fade the darker and lighter extensions of a range in its strip");
        });
    }

    fn show_top(&mut self, ui: &mut egui::Ui) {
        self.show_files(ui);
        self.show_controls(ui);
        let problems = [&self.palette.problem, &self.ranges.problem, &self.edit.problem];
        for problem in problems.into_iter().flatten() {
            ui.colored_label(ERROR_COLOR, problem);
        }
        match &self.exported {
            Some(Ok(message)) if self.model.mode == Mode::Colors => {
                ui.weak(message);
            }
            Some(Err(problem)) if self.model.mode == Mode::Colors => {
                ui.colored_label(ERROR_COLOR, problem);
            }
            _ => (),
        }
        if self.changed_on_disk {
            ui.horizontal(|ui| {
                ui.colored_label(
                    ERROR_COLOR,
                    format!("{} changed on disk; your unsaved edits are kept", self.ranges.get_name()),
                );
                if ui.button("Reload from disk").clicked() {
                    self.request(Pending::ReloadRanges);
                }
            });
        }
    }

    fn show_side(&mut self, ui: &mut egui::Ui, interaction: &mut Interaction) {
        if self.model.swatches.is_empty() {
            ui.weak("Open a palette image.");
            return;
        }
        interaction.merge(crate::grid::show_grid(ui, &self.model));
        ui.add_space(6f32);
        self.show_hovered(ui);
        ui.separator();
        if self.model.mode == Mode::Ranges {
            self.show_range(ui);
            ui.separator();
        }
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

    fn show_preview_pane(&mut self, ui: &mut egui::Ui, interaction: &mut Interaction) {
        ui.horizontal(|ui| {
            if ui
                .button(format!("Image: {}", self.preview_file.get_name()))
                .on_hover_text("open a texture or screenshot; it reloads when it changes")
                .clicked()
                && let Some(path) = rfd::FileDialog::new()
                    .add_filter("image", &["png", "bmp", "gif", "tga", "jpg", "jpeg"])
                    .pick_file()
            {
                self.preview_file.path = Some(path);
                self.load_preview();
            }
        });
        if let Some(problem) = &self.preview_file.problem {
            ui.colored_label(ERROR_COLOR, problem);
        }
        let elsewhere = self.hovered.filter(|_| !self.hovered_in_preview);
        let shown = crate::preview::show_preview(ui, &mut self.preview, &self.model, elsewhere);
        self.hovered_in_preview = shown.hovered.is_some();
        interaction.merge(shown);
    }

    /// The hovered color, in a box of fixed height so that what follows
    /// stays in place however many ranges the color is in
    fn show_hovered(&self, ui: &mut egui::Ui) {
        let row = ui.text_style_height(&egui::TextStyle::Body) + ui.spacing().item_spacing.y;
        let (rect, _) = ui.allocate_exact_size(egui::Vec2::new(ui.available_width(), row * 4f32), egui::Sense::hover());
        // A child that takes no room of its own: only the box above does,
        // and whatever does not fit in it is clipped
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(rect));
        child.set_clip_rect(rect.intersect(ui.clip_rect()));
        let picked = self.model.picked_index.filter(|_| self.model.mode == Mode::Colors);
        match self.hovered.or(picked) {
            Some(index) => {
                let (details, ranges) = self.model.describe(index);
                child.add(egui::Label::new(details).truncate());
                child.add(egui::Label::new(ranges).wrap());
            }
            None => {
                child.weak("point at a color to inspect it");
            }
        }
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
                let model = &mut self.model;
                model.definitions.insert(position, RangeDefinition { name, ..Default::default() });
                model.move_selection(|range| Some(range + usize::from(range >= position)));
                model.selected = Some(position);
                model.tool = Tool::Core;
            }
            let Some(range) = self.model.selected else {
                return;
            };
            if ui.button("Remove").clicked() {
                self.commit_name();
                let model = &mut self.model;
                model.definitions.remove(range);
                model.move_selection(|other| match other.cmp(&range) {
                    std::cmp::Ordering::Less => Some(other),
                    std::cmp::Ordering::Equal => None,
                    std::cmp::Ordering::Greater => Some(other - 1),
                });
                model.selected = Some(range.min(model.definitions.len().saturating_sub(1)));
                model.fix_selection();
            }
            let targets = [("Up", range.checked_sub(1)), ("Down", Some(range + 1).filter(|target| *target < count))];
            for (label, target) in targets {
                if ui.add_enabled(target.is_some(), egui::Button::new(label)).clicked()
                    && let Some(target) = target
                {
                    self.commit_name();
                    self.model.definitions.swap(range, target);
                    self.model.move_selection(|other| match other {
                        _ if other == range => Some(target),
                        _ if other == target => Some(range),
                        _ => Some(other),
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
                self.model.definitions[range].dark_name = chosen;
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
        if let Some(index) = interaction.clicked {
            self.model.picked_index = Some(index);
        }
        if interaction.stroke {
            self.commit_name();
        }
        for index in interaction.painted {
            self.model.apply_tool(self.model.tool, interaction.erase, index);
        }
    }

    /// Records the frame's edits for undo and brings the colors up to date
    fn finish_frame(&mut self, start: Snapshot, shown: (Mode, View, Option<usize>), held: bool) {
        let now = self.get_snapshot();
        if self.reset {
            self.reset = false;
            self.gesture = None;
        } else {
            let base = self.gesture.take().unwrap_or_else(|| start.clone());
            if now != base {
                match held {
                    true => self.gesture = Some(base),
                    false => {
                        self.undo.push(base);
                        self.redo.clear();
                    }
                }
            }
        }
        if now != start || shown != self.get_shown() {
            self.update();
        }
    }

    fn get_shown(&self) -> (Mode, View, Option<usize>) {
        (self.model.mode, self.model.view, self.model.selected_step)
    }

    /// Asks what to do with unsaved edits before closing or replacing them
    fn show_pending(&mut self, ctx: &egui::Context) {
        let Some(pending) = &self.pending else {
            return;
        };
        let (ranges, steps) = pending.get_concerns();
        let (ranges, steps) = (ranges && self.is_ranges_dirty(), steps && self.is_edit_dirty());
        let mut names = vec![];
        if ranges {
            names.push(self.ranges.get_name());
        }
        if steps {
            names.push(self.edit.get_name());
        }
        let mut choice = None;
        egui::Modal::new(egui::Id::unique("unsaved")).show(ctx, |ui| {
            ui.label(format!("Unsaved edits to {}.", names.join(" and ")));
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
        let go = match choice {
            Some(true) => (!ranges || self.save_ranges(false)) && (!steps || self.save_edit(false)),
            Some(false) => true,
            None => false,
        };
        if go && let Some(pending) = self.pending.take() {
            self.run(pending);
            if self.closing {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        }
    }
}

/// Settings along the range `old` follow it to its new name
fn rename_along(operation: &mut Operation, old: &str, new: &str) {
    let settings: Vec<&mut Setting> = match operation {
        Operation::Lightness { add } => vec![add],
        Operation::Hue { rotate, .. } => vec![rotate],
        Operation::Chroma { scale, .. } => vec![scale],
        Operation::Tint { amount, .. } => vec![amount],
        Operation::Replace { .. } => vec![],
    };
    for setting in settings {
        if let Setting::Along { range, .. } = setting
            && range == old
        {
            *range = new.to_string();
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

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        if ctx.input(|input| input.viewport().close_requested())
            && !self.closing
            && (self.is_ranges_dirty() || self.is_edit_dirty())
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.pending = Some(Pending::Close);
        }
        if self.pending.is_none() {
            self.handle_shortcuts(ctx);
        }
        let mut title = format!("dpal editor · {}{}", self.ranges.get_name(), get_mark(self.is_ranges_dirty()));
        if self.edit.path.is_some() || !self.model.steps.is_empty() {
            title += &format!(" · {}{}", self.edit.get_name(), get_mark(self.is_edit_dirty()));
        }
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        ctx.request_repaint_after(POLL_INTERVAL);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let start = self.get_snapshot();
        let shown = self.get_shown();
        let mut interaction = Interaction::default();
        egui::Panel::top("top").show(ui, |ui| self.show_top(ui));
        egui::Panel::left("palette")
            .resizable(true)
            .default_size(560f32)
            .show(ui, |ui| self.show_side(ui, &mut interaction));
        if self.model.mode == Mode::Colors {
            egui::Panel::right("steps")
                .resizable(true)
                .default_size(380f32)
                .show(ui, |ui| crate::steps::show_steps(ui, &mut self.model));
        }
        egui::CentralPanel::default().show(ui, |ui| {
            if self.show_preview {
                let width = ui.available_width() * 0.5;
                egui::Panel::right("preview")
                    .resizable(true)
                    .default_size(width)
                    .show(ui, |ui| self.show_preview_pane(ui, &mut interaction));
            }
            if self.model.definitions.is_empty() || self.model.swatches.is_empty() {
                return;
            }
            egui::Panel::bottom("chart")
                .resizable(true)
                .default_size(340f32)
                .show(ui, |ui| interaction.merge(crate::chart::show_chart(ui, &self.model)));
            interaction.merge(crate::strips::show_strips(ui, &self.model));
        });
        self.apply(interaction);
        let held = ui.input(|input| input.pointer.any_down());
        self.finish_frame(start, shown, held);
        let ctx = ui.ctx().clone();
        self.show_pending(&ctx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_paths_are_relative() {
        let directory = Path::new("/projects/doom/edits");
        assert_eq!(get_relative(Path::new("/projects/doom/edits/out.png"), directory), "out.png");
        assert_eq!(get_relative(Path::new("/projects/doom/luts/doom.png"), directory), "../luts/doom.png");
        assert_eq!(get_relative(Path::new("/projects/doom/edits/sub/a.ranges"), directory), "sub/a.ranges");
    }
}
