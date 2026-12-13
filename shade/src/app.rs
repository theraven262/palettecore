//! Window state: files loaded, edited, saved and reloaded when they change
//! on disk, and the history of edits

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use palettecore::LoadedImage;
use palettecore::color_palette::{PaletteConstructionError, PaletteError, RangeDefinition, RangeSet};
use palettecore::palette_edit::{Effects, Operation, PaletteEdit, PaletteFormat, Setting, Step, save_colors, save_playpal};
use eframe::egui::{self, Color32, Key, KeyboardShortcut, Modifiers};

use palettecore_widgets::{History, Watched, choose_save_path, get_modified, get_relative, show_fixed_rows};
use serde::{Deserialize, Serialize};

use crate::player::Player;
use crate::model::{Interaction, Mode, Model, Pick, Tool, View};
use crate::preview::{Preview, read_image};

const POLL_INTERVAL: Duration = Duration::from_millis(250);
pub const ERROR_COLOR: Color32 = Color32::from_rgb(230, 90, 90);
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
const EFFECT_TOOLS: [ToolEntry; 1] = [SELECT];
const COLOR_TOOLS: [ToolEntry; 2] = [
    SELECT,
    (Tool::Weight, Key::W, "Weight", "paint the selected step's weights with the brush"),
];

fn get_mark(dirty: bool) -> &'static str {
    match dirty {
        true => " *",
        false => "",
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

/// What the colors shown depend on besides the edits: mode, view,
/// selected step, and the PLAYPAL palette chosen and played
type Shown = (Mode, View, Option<usize>, usize, Option<usize>);

/// What undo restores
#[derive(Clone, PartialEq)]
struct Snapshot {
    definitions: Vec<RangeDefinition>,
    steps: Vec<Step>,
    effects: Option<Effects>,
}

/// Where the files open last are remembered between runs
const PATHS_KEY: &str = "paths";

/// The files open last
#[derive(Serialize, Deserialize, Default)]
struct Paths {
    palette: Option<PathBuf>,
    ranges: Option<PathBuf>,
    /// The color steps, which name their own palette and ranges
    steps: Option<PathBuf>,
    /// Preview files and folders
    previews: Vec<PathBuf>,
}

pub struct App {
    palette: Watched,
    ranges: Watched,
    /// The file of color steps
    edit: Watched,
    /// Where the edited colors are exported
    output: Option<PathBuf>,
    player: Player,
    /// The texture or screenshot previewed
    preview: Preview,
    show_preview: bool,
    /// The hovered color was pointed at in the preview
    hovered_in_preview: bool,
    palette_size: (usize, usize),
    model: Model,
    /// The definitions as last loaded or saved
    saved_definitions: Vec<RangeDefinition>,
    saved_steps: Vec<Step>,
    saved_effects: Option<Effects>,
    history: History<Snapshot>,
    /// The name being typed for the selected range
    name_buffer: Option<(usize, String)>,
    /// Problems palettecore finds in the definitions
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
    /// Opens the files given; without a palette, ranges or steps, the
    /// files open last that still exist, and without previews, the
    /// previews shown last
    pub fn new(
        storage: Option<&dyn eframe::Storage>,
        palette: Option<PathBuf>,
        ranges: Option<PathBuf>,
        edit: Option<PathBuf>,
        previews: Vec<PathBuf>,
    ) -> Self {
        let remembered: Paths = storage.and_then(|storage| eframe::get_value(storage, PATHS_KEY)).unwrap_or_default();
        let existing = |path: Option<PathBuf>| path.filter(|path| path.exists());
        let (palette, ranges, edit) = match palette.is_some() || ranges.is_some() || edit.is_some() {
            true => (palette, ranges, edit),
            false => (existing(remembered.palette), existing(remembered.ranges), existing(remembered.steps)),
        };
        let previews = match previews.is_empty() {
            true => remembered.previews.into_iter().filter(|path| path.exists()).collect(),
            false => previews,
        };
        let mut app = App {
            palette: Watched::default(),
            ranges: Watched::default(),
            edit: Watched::default(),
            output: None,
            player: Player::new(),
            preview: Preview::new(),
            show_preview: !previews.is_empty(),
            hovered_in_preview: false,
            palette_size: (0, 0),
            model: Model::new(),
            saved_definitions: vec![],
            saved_steps: vec![],
            saved_effects: None,
            history: History::default(),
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
        app.load_palette();
        let read = |path: &std::path::Path| read_image(path, &app.model.source);
        app.preview.files.add(previews.into_iter().map(absolute).collect(), &read);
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
        self.model.steps != self.saved_steps || self.model.effects != self.saved_effects
    }

    fn get_snapshot(&self) -> Snapshot {
        Snapshot {
            definitions: self.model.definitions.clone(),
            steps: self.model.steps.clone(),
            effects: self.model.effects.clone(),
        }
    }

    fn clear_history(&mut self) {
        self.history.clear();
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
        let source = &self.model.source;
        self.preview.files.reload(&|path: &std::path::Path| read_image(path, source));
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

    /// Saves the ranges, asking for a file when there is none; false when
    /// nothing was saved
    fn save_ranges(&mut self, choose: bool) -> bool {
        let path = match (&self.ranges.path, choose) {
            (Some(path), false) => path.clone(),
            (current, _) => match choose_save_path(current.as_deref(), &[("ranges", "ranges")]) {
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
        self.model.effects = edit.effects;
        self.saved_effects = self.model.effects.clone();
        self.model.steps = edit.steps;
        self.model.selected_step = (!self.model.steps.is_empty()).then_some(0);
        self.saved_steps = self.model.steps.clone();
        self.edit.modified = get_modified(&path);
        self.edit.path = Some(path);
        self.edit.problem = None;
        self.exported = None;
        if self.model.mode == Mode::Ranges {
            self.model.mode = Mode::Colors;
        }
        self.clear_history();
        self.update();
    }

    fn create_edit(&mut self) {
        self.edit = Watched::default();
        self.output = None;
        self.model.steps.clear();
        self.saved_steps.clear();
        self.model.effects = None;
        self.saved_effects = None;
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
            (current, _) => match choose_save_path(current.as_deref(), &[("palette edit", "ron")]) {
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
            effects: self.model.effects.clone(),
        };
        match edit.save(&path) {
            Ok(()) => {
                self.edit.modified = get_modified(&path);
                self.edit.path = Some(path);
                self.edit.problem = None;
                self.saved_steps = self.model.steps.clone();
                self.saved_effects = self.model.effects.clone();
                true
            }
            Err(error) => {
                self.edit.problem = Some(format!("could not save: {error}"));
                false
            }
        }
    }

    /// Writes the result as the output's extension says: `.lmp` the
    /// PLAYPAL, every palette of the effects (only the result without a
    /// layout), `.wad` a WAD holding it, anything else the palette image
    fn export(&mut self, choose: bool) {
        let formats = [("PNG image", "png"), ("PLAYPAL lump", "lmp"), ("WAD", "wad")];
        let path = match (&self.output, choose) {
            (Some(path), false) => path.clone(),
            (current, _) => match choose_save_path(current.as_deref(), &formats) {
                Some(path) => path,
                None => return,
            },
        };
        let absolute = |path: &Path| std::path::absolute(path).ok();
        if self.palette.path.as_deref().is_some_and(|palette| absolute(palette) == absolute(&path)) {
            self.exported = Some(Err("the output would replace the source palette; choose another file".to_string()));
            return;
        }
        self.output = Some(path.clone());
        let extension = path.extension().map(|extension| extension.to_string_lossy().to_lowercase());
        self.exported = Some(match extension.as_deref() {
            Some("lmp" | "wad") => {
                let palettes = self.model.get_playpal();
                save_playpal(&palettes, &path)
                    .map(|()| format!("exported {} palettes to {}", palettes.len(), path.display()))
                    .map_err(|error| error.to_string())
            }
            _ => {
                let (width, height) = self.palette_size;
                save_colors(&self.model.get_result(), PaletteFormat::Png { width, height }, &path)
                    .map(|()| format!("exported to {}", path.display()))
                    .map_err(|error| error.to_string())
            }
        });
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
        let snapshot = match redo {
            true => self.history.apply_redo(current),
            false => self.history.apply_undo(current),
        };
        if let Some(snapshot) = snapshot {
            self.model.definitions = snapshot.definitions;
            self.model.steps = snapshot.steps;
            self.model.effects = snapshot.effects;
            self.name_buffer = None;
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
        // Steps along the range follow it
        for step in &mut self.model.steps {
            rename_along(&mut step.operation, &old, &name);
        }
        // So do the effects' settings for it, keeping their place
        for settings in self.model.effects.iter_mut().flat_map(|effects| effects.settings.values_mut()) {
            if let Some(position) = settings.ranges.get_index_of(&old) {
                let fields = settings.ranges.shift_remove(&old).unwrap_or_default();
                settings.ranges.shift_insert(position, name.clone(), fields);
            }
        }
    }

    /// Reloads files changed by another program, keeping unsaved edits
    fn poll(&mut self) {
        if self.last_poll.elapsed() < POLL_INTERVAL {
            return;
        }
        self.last_poll = Instant::now();
        let changed = |watched: &Watched| watched.has_changed();
        if changed(&self.palette) {
            self.load_palette();
        } else {
            let source = &self.model.source;
            self.preview.files.poll(&|path: &std::path::Path| read_image(path, source));
        }
        if changed(&self.ranges) {
            match self.is_ranges_dirty() {
                true => {
                    self.ranges.update_modified();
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
            Mode::Effects => &EFFECT_TOOLS,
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
            if self.model.mode != Mode::Ranges {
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
            .on_hover_text(
                "write the result by the file's extension: .png the palette image, .lmp the PLAYPAL with \
                 every palette of the effects, .wad a WAD holding that PLAYPAL",
            )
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
            ui.selectable_value(&mut self.model.mode, Mode::Effects, "Effects")
                .on_hover_text("the extra palettes of a PLAYPAL, made from the result");
            if self.model.mode != mode {
                self.model.tool = Tool::Select;
            }
            ui.separator();
            if ui
                .add_enabled(self.history.can_undo(), egui::Button::new("Undo"))
                .on_hover_text("Ctrl+Z")
                .clicked()
            {
                self.apply_history(false);
            }
            if ui
                .add_enabled(self.history.can_redo(), egui::Button::new("Redo"))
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
            Some(Ok(message)) if self.model.mode != Mode::Ranges => {
                ui.weak(message);
            }
            Some(Err(problem)) if self.model.mode != Mode::Ranges => {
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
        let elsewhere = self.hovered.filter(|_| !self.hovered_in_preview);
        let shown = crate::preview::show_preview(ui, &mut self.preview, &self.model, elsewhere);
        self.hovered_in_preview = shown.hovered.is_some();
        interaction.merge(shown);
    }

    /// The hovered color, in a box of fixed height so that what follows
    /// stays in place however many ranges the color is in
    fn show_hovered(&self, ui: &mut egui::Ui) {
        let picked = self.model.picked_index.filter(|_| self.model.mode == Mode::Colors);
        show_fixed_rows(ui, 4, |ui| match self.hovered.or(picked) {
            Some(index) => {
                let (details, ranges) = self.model.describe(index);
                ui.add(egui::Label::new(details).truncate());
                ui.add(egui::Label::new(ranges).wrap());
            }
            None => {
                ui.weak("point at a color to inspect it");
            }
        });
    }

    /// The selected range's name and place among the ranges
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
    fn finish_frame(&mut self, start: Snapshot, shown: Shown, held: bool) {
        let now = self.get_snapshot();
        self.history.record(&start, &now, held);
        if now != start || shown != self.get_shown() {
            self.update();
        }
    }

    fn get_shown(&self) -> Shown {
        let model = &self.model;
        (model.mode, model.view, model.selected_step, model.shown_palette, model.played_palette)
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
        Operation::SetHue { hue, .. } => vec![hue],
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
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let paths = Paths {
            palette: self.palette.path.clone(),
            ranges: self.ranges.path.clone(),
            steps: self.edit.path.clone(),
            previews: self.preview.files.get_paths(),
        };
        eframe::set_value(storage, PATHS_KEY, &paths);
    }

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
        let mut title = format!("shade · {}{}", self.ranges.get_name(), get_mark(self.is_ranges_dirty()));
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
        if self.model.mode == Mode::Effects {
            egui::Panel::right("effects")
                .resizable(true)
                .default_size(380f32)
                .show(ui, |ui| crate::effects::show_effects(ui, &mut self.model, &mut self.player));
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
