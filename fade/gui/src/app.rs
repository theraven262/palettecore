//! Window state: the fade settings loaded, edited, saved and reloaded when
//! they change on disk, the palette they name, and the colormap they give

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{self, Key, KeyboardShortcut, Modifiers};
use pal_fade::colormap::{Cell, FADE_ROWS, INVULN_ROW, ROWS, create_cells, create_colormap};
use pal_fade::output::{COLORMAP_LUMP, FOGMAP_LUMP, SavedMap, save_maps};
use pal_fade::settings::{FadeSettings, FogSetting, ResolvedFade, ResolvedTarget};
use palettecore::color_palette::{PaletteIndex, RangeId};
use palettecore_widgets::{History, ImageGroup, ImageLayer, ImageView, Watched, choose_save_path, show_fixed_rows};
use serde::{Deserialize, Serialize};

use crate::Cli;
use crate::chart::{FogEdge, FogLines, StopLine};
use crate::document::{Document, Loaded};
use crate::preview::Preview;
use crate::edit::{ERROR_COLOR, paint_swatch};

const POLL_INTERVAL: Duration = Duration::from_millis(250);
const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const UNDO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Z);
const REDO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::Z);
const REDO_Y: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Y);
const IMAGE_EXTENSIONS: [&str; 4] = ["png", "bmp", "gif", "tga"];
const PATHS_KEY: &str = "paths";

/// The files last open, remembered between runs
#[derive(Serialize, Deserialize, Default, Clone)]
struct Paths {
    settings: Option<PathBuf>,
    /// The palette and definitions of settings never saved
    palette: Option<PathBuf>,
    definitions: Option<PathBuf>,
    /// Capture and texture files and folders
    #[serde(default)]
    captures: Vec<PathBuf>,
    #[serde(default)]
    textures: Vec<PathBuf>,
}

/// What waits for unsaved edits to be saved or discarded
enum Pending {
    Close,
    Open(PathBuf),
    New,
    Reload,
}

fn get_mark(dirty: bool) -> &'static str {
    match dirty {
        true => " *",
        false => "",
    }
}

fn get_file_name(path: Option<&Path>) -> String {
    path.and_then(Path::file_name)
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "none".to_string())
}

/// The colormap and fog map formats: an image, the bare lump, or a WAD
/// holding the lump
const MAP_FORMATS: &[(&str, &str)] = &[("PNG image", "png"), ("lump", "lmp"), ("WAD", "wad")];

pub struct App {
    /// The `.fade` file
    file: Watched,
    /// The palette and definitions as loaded, watched for changes
    palette: Watched,
    definitions: Watched,
    document: Document,
    /// The document as in its file
    saved: Document,
    history: History<Document>,
    loaded: Option<Loaded>,
    /// Why there is no palette to show
    load_problem: Option<String>,
    fades: Result<HashMap<RangeId, ResolvedFade>, Vec<String>>,
    cells: Vec<Cell>,
    /// Changes whenever the cells may have
    generation: u64,
    view: ImageView,
    /// The range whose settings are edited; None for the defaults
    selected: Option<String>,
    /// The range the chart shows: the one selected, or the one selected
    /// last while the defaults are edited
    charted: Option<String>,
    /// The column (palette index) and row under the pointer last frame
    hovered: Option<(usize, usize)>,
    /// Whether the views show the fog map rather than the colormap
    show_fog: bool,
    preview: Preview,
    show_preview: bool,
    /// The palette index and row under the pointer in the preview
    preview_hovered: Option<(usize, usize)>,
    exported: Option<Result<String, String>>,
    /// The file changed on disk while there were unsaved edits
    changed_on_disk: bool,
    pending: Option<Pending>,
    closing: bool,
    title: String,
    last_poll: Instant,
}

impl App {
    pub fn new(storage: Option<&dyn eframe::Storage>, cli: Cli) -> Self {
        let remembered: Paths = storage
            .and_then(|storage| eframe::get_value(storage, PATHS_KEY))
            .unwrap_or_default();
        let mut app = App {
            file: Watched::default(),
            palette: Watched::default(),
            definitions: Watched::default(),
            document: Document::default(),
            saved: Document::default(),
            history: History::default(),
            loaded: None,
            load_problem: None,
            fades: Ok(HashMap::new()),
            cells: vec![],
            generation: 0,
            view: ImageView::new("colormap"),
            selected: None,
            charted: None,
            hovered: None,
            show_fog: false,
            preview: Preview::new(),
            show_preview: !remembered.captures.is_empty() || !remembered.textures.is_empty(),
            preview_hovered: None,
            exported: None,
            changed_on_disk: false,
            pending: None,
            closing: false,
            title: String::new(),
            last_poll: Instant::now(),
        };
        let absolute = |path: PathBuf| std::path::absolute(&path).unwrap_or(path);
        let (captures, textures) = (remembered.captures.clone(), remembered.textures.clone());
        match cli.settings.or(remembered.settings) {
            Some(path) => app.open_file(absolute(path)),
            None => {
                app.document.palette = remembered.palette;
                app.document.definitions = remembered.definitions;
                app.saved = app.document.clone();
                app.load_palette();
            }
        }
        app.preview.add(captures, textures, app.loaded.as_ref());
        app
    }

    fn is_dirty(&self) -> bool {
        self.document != self.saved
    }

    fn get_paths(&self) -> Paths {
        Paths {
            settings: self.file.path.clone(),
            palette: self.document.palette.clone(),
            definitions: self.document.definitions.clone(),
            captures: self.preview.captures.get_paths(),
            textures: self.preview.textures.get_paths(),
        }
    }

    /// Loads the palette and definitions the document names
    fn load_palette(&mut self) {
        self.palette = Watched::new(self.document.palette.clone());
        self.definitions = Watched::new(self.document.definitions.clone());
        self.palette.update_modified();
        self.definitions.update_modified();
        self.loaded = None;
        self.load_problem = match (&self.document.palette, &self.document.definitions) {
            (Some(palette), Some(definitions)) => match Loaded::load(palette, definitions) {
                Ok(loaded) => {
                    self.loaded = Some(loaded);
                    None
                }
                Err(problem) => Some(problem),
            },
            (None, _) => Some("Choose a palette image.".to_string()),
            (_, None) => Some("Choose the palette's range definitions.".to_string()),
        };
        self.view.request_fit();
        // Textures are matched against the palette and captures checked
        // against its size
        self.preview.reload(self.loaded.as_ref());
        self.update();
    }

    /// Brings the colormap up to date with the settings
    fn update(&mut self) {
        self.generation += 1;
        let Some(loaded) = &self.loaded else {
            self.fades = Ok(HashMap::new());
            self.cells.clear();
            return;
        };
        self.fades = self.document.create_settings(Path::new("")).resolve(&loaded.palette);
        self.cells = match &self.fades {
            Ok(fades) => create_cells(&loaded.palette, fades, self.show_fog),
            Err(_) => vec![],
        };
    }

    fn open_file(&mut self, path: PathBuf) {
        let settings = match FadeSettings::load(&path) {
            Ok(settings) => settings,
            Err(problem) => {
                self.file.problem = Some(problem);
                return;
            }
        };
        let directory = path.parent().map(Path::to_path_buf).unwrap_or_default();
        self.document = Document::create_from_settings(settings, &directory);
        self.saved = self.document.clone();
        self.file = Watched::new(Some(path));
        self.file.update_modified();
        self.history.clear();
        self.selected = None;
        self.changed_on_disk = false;
        self.exported = None;
        self.load_palette();
    }

    /// Starts settings that set nothing, for the palette open now
    fn create_file(&mut self) {
        self.document = Document {
            palette: self.document.palette.clone(),
            definitions: self.document.definitions.clone(),
            ..Document::default()
        };
        self.saved = self.document.clone();
        self.file = Watched::default();
        self.history.clear();
        self.selected = None;
        self.changed_on_disk = false;
        self.exported = None;
        self.update();
    }

    /// Saves the settings, asking for a file when there is none; false
    /// when nothing was saved
    fn save_file(&mut self, choose: bool) -> bool {
        let path = match (&self.file.path, choose) {
            (Some(path), false) => path.clone(),
            (current, _) => match choose_save_path(current.as_deref(), &[("fade settings", "fade")]) {
                Some(path) => path,
                None => return false,
            },
        };
        let directory = path.parent().map(Path::to_path_buf).unwrap_or_default();
        match self.document.create_settings(&directory).save(&path) {
            Ok(()) => {
                self.file = Watched::new(Some(path));
                self.file.update_modified();
                self.saved = self.document.clone();
                self.changed_on_disk = false;
                true
            }
            Err(problem) => {
                self.file.problem = Some(format!("could not save: {problem}"));
                false
            }
        }
    }

    /// Asks where the fog map goes
    fn choose_fog_output(&mut self) {
        if let Some(path) = choose_save_path(self.document.fog_output.as_deref(), MAP_FORMATS) {
            self.document.fog_output = Some(path);
        }
    }

    /// Writes the colormap, and the fog map when it has a file, each as
    /// its extension says (see `save_maps`)
    fn export(&mut self, choose: bool) {
        let path = match (&self.document.output, choose) {
            (Some(path), false) => path.clone(),
            (current, _) => match choose_save_path(current.as_deref(), MAP_FORMATS) {
                Some(path) => path,
                None => return,
            },
        };
        self.document.output = Some(path.clone());
        let (Some(loaded), Ok(fades)) = (&self.loaded, &self.fades) else {
            return;
        };
        let absolute = |path: &Path| std::path::absolute(path).ok();
        let mut maps = vec![];
        for (path, fog, lump) in
            [(Some(path), false, COLORMAP_LUMP), (self.document.fog_output.clone(), true, FOGMAP_LUMP)]
        {
            let Some(path) = path else {
                continue;
            };
            if self.document.palette.as_deref().is_some_and(|palette| absolute(palette) == absolute(&path)) {
                self.exported = Some(Err(format!("{} would replace the palette; choose another file", path.display())));
                return;
            }
            match create_colormap(&loaded.palette, fades, fog) {
                Ok(image) => maps.push(SavedMap { image, path, lump }),
                Err(error) => {
                    self.exported = Some(Err(error.to_string()));
                    return;
                }
            }
        }
        let mut written: Vec<String> = maps.iter().map(|map| map.path.display().to_string()).collect();
        written.dedup();
        self.exported = Some(match save_maps(&loaded.palette, &maps) {
            Ok(()) => Ok(format!("exported to {}", written.join(" and "))),
            Err(error) => Err(error),
        });
    }

    fn apply_history(&mut self, redo: bool) {
        let current = self.document.clone();
        let snapshot = match redo {
            true => self.history.apply_redo(current),
            false => self.history.apply_undo(current),
        };
        if let Some(snapshot) = snapshot {
            self.document = snapshot;
            self.apply_document_change();
        }
    }

    /// After the document changed: loads another palette or definitions
    /// if it names them, otherwise brings the colormap up to date
    fn apply_document_change(&mut self) {
        match self.palette.path != self.document.palette || self.definitions.path != self.document.definitions {
            true => self.load_palette(),
            false => self.update(),
        }
    }

    /// Reloads files changed by another program, keeping unsaved edits
    fn poll(&mut self) {
        if self.last_poll.elapsed() < POLL_INTERVAL {
            return;
        }
        self.last_poll = Instant::now();
        if self.palette.has_changed() || self.definitions.has_changed() {
            self.load_palette();
        } else {
            self.preview.poll(self.loaded.as_ref());
        }
        if self.file.has_changed() {
            match self.is_dirty() {
                true => {
                    self.file.update_modified();
                    self.changed_on_disk = true;
                }
                false => {
                    if let Some(path) = self.file.path.clone() {
                        self.open_file(path);
                    }
                }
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
            Pending::Open(path) => self.open_file(path),
            Pending::New => self.create_file(),
            Pending::Reload => {
                if let Some(path) = self.file.path.clone() {
                    self.open_file(path);
                }
            }
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.input_mut(|input| input.consume_shortcut(&SAVE)) {
            self.save_file(false);
        }
        // While typing, the text field undoes its own edits
        if !ctx.egui_wants_keyboard_input() {
            if ctx.input_mut(|input| input.consume_shortcut(&REDO) || input.consume_shortcut(&REDO_Y)) {
                self.apply_history(true);
            } else if ctx.input_mut(|input| input.consume_shortcut(&UNDO)) {
                self.apply_history(false);
            }
        }
    }

    fn show_files(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(format!("Settings: {}{}", self.file.get_name(), get_mark(self.is_dirty())))
                .on_hover_text("open fade settings, with the palette and definitions they name")
                .clicked()
                && let Some(path) = rfd::FileDialog::new().add_filter("fade settings", &["fade"]).pick_file()
            {
                self.request(Pending::Open(path));
            }
            if ui.button("New").on_hover_text("start settings that set nothing, for this palette").clicked() {
                self.request(Pending::New);
            }
            if ui
                .add_enabled(self.is_dirty() || self.file.path.is_none(), egui::Button::new("Save"))
                .on_hover_text("Ctrl+S")
                .clicked()
            {
                self.save_file(false);
            }
            if ui.button("Save as…").clicked() {
                self.save_file(true);
            }
            ui.separator();
            if ui
                .button(format!("Palette: {}", get_file_name(self.document.palette.as_deref())))
                .clicked()
                && let Some(path) = rfd::FileDialog::new().add_filter("image", &IMAGE_EXTENSIONS).pick_file()
            {
                self.document.palette = Some(path);
            }
            if ui
                .button(format!("Ranges: {}", get_file_name(self.document.definitions.as_deref())))
                .on_hover_text("the palette's range definitions")
                .clicked()
                && let Some(path) = rfd::FileDialog::new().add_filter("ranges", &["ranges"]).pick_file()
            {
                self.document.definitions = Some(path);
            }
            ui.separator();
            let ready = self.loaded.is_some() && self.fades.is_ok();
            let label = match &self.document.output {
                Some(path) => format!("Export {}", get_file_name(Some(path))),
                None => "Export…".to_string(),
            };
            if ui
                .add_enabled(ready, egui::Button::new(label))
                .on_hover_text("write the colormap as a PNG")
                .clicked()
            {
                self.export(false);
            }
            if self.document.output.is_some() && ui.add_enabled(ready, egui::Button::new("Export as…")).clicked() {
                self.export(true);
            }
            let fog_label = match &self.document.fog_output {
                Some(path) => format!("Fog map: {}", get_file_name(Some(path))),
                None => "Fog map…".to_string(),
            };
            if ui
                .button(fog_label)
                .on_hover_text("where Export also writes the colormap with fog, as Hexen's FOGMAP")
                .clicked()
            {
                self.choose_fog_output();
            }
            if self.document.fog_output.is_some()
                && ui.small_button("✕").on_hover_text("write no fog map").clicked()
            {
                self.document.fog_output = None;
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
            if ui
                .checkbox(&mut self.show_fog, "Fog map")
                .on_hover_text("show the colormap with fog in the chart, the colormap and the previews")
                .changed()
            {
                self.update();
            }
            ui.checkbox(&mut self.show_preview, "Preview")
                .on_hover_text("captures of a scene and textures with the colormap");
        });
    }

    fn show_top(&mut self, ui: &mut egui::Ui) {
        self.show_files(ui);
        for problem in [&self.file.problem].into_iter().flatten() {
            ui.colored_label(ERROR_COLOR, problem);
        }
        match &self.exported {
            Some(Ok(message)) => {
                ui.weak(message);
            }
            Some(Err(problem)) => {
                ui.colored_label(ERROR_COLOR, problem);
            }
            None => (),
        }
        if self.changed_on_disk {
            ui.horizontal(|ui| {
                ui.colored_label(
                    ERROR_COLOR,
                    format!("{} changed on disk; your unsaved edits are kept", self.file.get_name()),
                );
                if ui.button("Reload from disk").clicked() {
                    self.request(Pending::Reload);
                }
            });
        }
    }

    /// What the hovered cell is, with the source and result colors, in a
    /// box of fixed height
    fn show_hovered_cell(&self, ui: &mut egui::Ui, hovered: Option<(usize, usize)>) {
        show_fixed_rows(ui, 4, |ui| {
            let Some(((column, row), loaded)) = hovered.zip(self.loaded.as_ref()) else {
                ui.weak("point at the chart or the colormap to see what a color becomes in a row");
                return;
            };
            let Some(cell) = self.cells.get(row * loaded.colors.len() + column) else {
                return;
            };
            let range = loaded.ids[loaded.range_of[column]];
            ui.horizontal(|ui| {
                paint_swatch(ui, loaded.colors[column]);
                ui.label(format!(
                    "index {column} · {} · lightness {:.1}",
                    loaded.get_name(range),
                    loaded.lightness[column]
                ));
            });
            let how = match row {
                0..FADE_ROWS => {
                    let amount = self.fades.as_ref().ok().map_or(0f32, |fades| fades[&range].falloff.get_amount(row));
                    format!("row {row}: darkened by {:.0}% to lightness {:.1}", amount * 100f32, cell.lightness)
                }
                INVULN_ROW => format!("row {row}, invulnerability: inverted to lightness {:.1}", cell.lightness),
                _ => format!("row {row}: always index 0"),
            };
            let how = match cell.fog {
                Some((amount, before)) => format!("{how}; fog {:.0}% over index {}", amount * 100f32, before.get_position()),
                None => how,
            };
            ui.label(how);
            let result = cell.index.get_position();
            ui.horizontal(|ui| {
                paint_swatch(ui, loaded.colors[result]);
                let from = match (cell.range, cell.stop) {
                    (_, Some((at, ResolvedTarget::Index(_)))) => format!("set by the stop at {at}"),
                    (Some(found), Some((at, _))) => format!("from {}, below the stop at {at}", loaded.get_name(found)),
                    (Some(found), None) => format!("from {}", loaded.get_name(found)),
                    (None, _) => String::new(),
                };
                ui.label(format!(
                    "→ index {result} · lightness {:.1} · {from}",
                    loaded.palette.get_lightness(PaletteIndex::from(result))
                ));
            });
        });
    }

    /// The chart of the charted range with the colormap below it, or why
    /// they cannot be shown
    fn show_centre(&mut self, ui: &mut egui::Ui) {
        let hovered_before = self.hovered;
        self.hovered = None;
        let Some(loaded) = &self.loaded else {
            ui.weak(self.load_problem.as_deref().unwrap_or_default());
            return;
        };
        if let Err(problems) = &self.fades {
            ui.colored_label(ERROR_COLOR, "The settings have problems:");
            for problem in problems {
                ui.colored_label(ERROR_COLOR, problem);
            }
            return;
        }
        let mut hovered = None;
        let mut picked = None;
        egui::Panel::bottom("colormap").resizable(true).default_size(200f32).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.strong("Colormap");
                self.view.show_zoom_controls(ui);
                ui.weak("click a color to edit its range");
            });
            let cells = &self.cells;
            let create_pixels = || cells.iter().map(|cell| loaded.colors[cell.index.get_position()]).collect();
            let groups = [ImageGroup {
                label: None,
                layers: vec![ImageLayer {
                    width: loaded.colors.len(),
                    height: ROWS,
                    key: self.generation,
                    create_pixels: &create_pixels,
                }],
            }];
            let response = self.view.show(ui, &groups);
            if let Some(hover) = response.hovered {
                hovered = Some((hover.x, hover.y));
                if response.clicked {
                    picked = Some(loaded.names[loaded.range_of[hover.x]].clone());
                }
            }
        });
        let charted = self.charted.as_ref().and_then(|name| loaded.names.iter().position(|other| other == name));
        let (stops, edited) = self.get_stop_lines();
        let mut moved = None;
        let mut moved_fog = None;
        // The chart takes the room above the colormap
        match &self.charted {
            Some(name) => ui.strong(format!("How {name} fades")),
            None => ui.strong("Select a range to chart how it fades"),
        };
        let shown = hovered.or(self.preview_hovered).or(hovered_before);
        self.show_hovered_cell(ui, shown);
        ui.separator();
        if let Some(range) = charted {
            let highlighted = shown.map(|(column, _)| column);
            let fog = self.get_fog_lines();
            let response = crate::chart::show_chart(ui, loaded, &self.cells, range, &stops, highlighted, fog);
            hovered = hovered.or(response.hovered);
            moved = response.moved;
            moved_fog = response.moved_fog;
        }
        self.hovered = hovered;
        if let Some(name) = picked {
            self.selected = Some(name);
        }
        if let Some((position, at)) = moved {
            self.move_stop(edited.as_deref(), position, at);
        }
        if let Some((edge, row)) = moved_fog {
            self.move_fog(edge, row);
        }
    }

    /// The entry whose fog applies to the charted range, None for the
    /// defaults, and that fog's rows; nothing when the range has no fog
    fn get_fog_owner(&self) -> Option<(Option<String>, usize, usize)> {
        let charted = self.charted.as_ref()?;
        let own = self.document.ranges.get(charted).and_then(|fade| fade.fog);
        let (owner, fog) = match own {
            Some(fog) => (Some(charted.clone()), fog),
            None => (None, self.document.default.fog?),
        };
        match fog {
            FogSetting::Fog { start, end, .. } => Some((owner, start, end)),
            FogSetting::Off => None,
        }
    }

    fn get_fog_lines(&self) -> Option<FogLines> {
        let (owner, start, end) = self.get_fog_owner()?;
        Some(FogLines {
            start,
            end,
            editable: owner == self.selected,
        })
    }

    /// Moves the start or end row of the fog of the entry edited, keeping
    /// the start no later than the end
    fn move_fog(&mut self, edge: FogEdge, row: usize) {
        let Some(loaded) = &self.loaded else {
            return;
        };
        let Some((owner, _, _)) = self.get_fog_owner() else {
            return;
        };
        let mut fade = self.document.get_fade(owner.as_deref());
        let Some(FogSetting::Fog { start, end, .. }) = &mut fade.fog else {
            return;
        };
        match edge {
            FogEdge::Start => *start = row.min(*end),
            FogEdge::End => *end = row.max(*start),
        }
        let names = loaded.names.clone();
        self.document.set_fade(owner.as_deref(), fade, &names);
    }

    /// The stops that apply to the charted range, editable when the entry
    /// edited sets them; also the entry they belong to, None for the
    /// defaults
    fn get_stop_lines(&self) -> (Vec<StopLine>, Option<String>) {
        let Some(charted) = &self.charted else {
            return (vec![], None);
        };
        let own = self.document.ranges.get(charted).and_then(|fade| fade.stops.as_ref());
        let (stops, owner) = match own {
            Some(stops) => (stops, Some(charted.clone())),
            None => match &self.document.default.stops {
                Some(stops) => (stops, None),
                None => return (vec![], None),
            },
        };
        let editable = owner == self.selected;
        let lines = stops
            .iter()
            .map(|stop| StopLine {
                at: stop.at,
                label: crate::edit::describe_target(&stop.to),
                editable,
            })
            .collect();
        (lines, owner)
    }

    /// Moves a stop of `entry` (None for the defaults) to `at`, kept off
    /// the lightness of the entry's other stops
    fn move_stop(&mut self, entry: Option<&str>, position: usize, at: f32) {
        let Some(loaded) = &self.loaded else {
            return;
        };
        let mut fade = self.document.get_fade(entry);
        let Some(stops) = &mut fade.stops else {
            return;
        };
        let mut at = at;
        while stops.iter().enumerate().any(|(other, stop)| other != position && stop.at == at) {
            at = ((at + 0.1f32) * 10f32).round() / 10f32;
        }
        if let Some(stop) = stops.get_mut(position) {
            stop.at = at;
        }
        let names = loaded.names.clone();
        self.document.set_fade(entry, fade, &names);
    }

    /// Asks what to do with unsaved edits before closing or replacing them
    fn show_pending(&mut self, ctx: &egui::Context) {
        if self.pending.is_none() {
            return;
        }
        let mut choice = None;
        egui::Modal::new(egui::Id::unique("unsaved")).show(ctx, |ui| {
            ui.label(format!("Unsaved edits to {}.", self.file.get_name()));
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
            Some(true) => self.save_file(false),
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
        let title = format!("fade · {}{}", self.file.get_name(), get_mark(self.is_dirty()));
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        ctx.request_repaint_after(POLL_INTERVAL);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let start = self.document.clone();
        egui::Panel::top("top").show(ui, |ui| self.show_top(ui));
        if let Some(loaded) = &self.loaded {
            let mut removed = None;
            egui::Panel::left("ranges")
                .resizable(true)
                .default_size(200f32)
                .show(ui, |ui| {
                    removed = crate::edit::show_list(ui, &self.document, loaded, &mut self.selected);
                });
            if let Some(name) = removed {
                self.document.ranges.shift_remove(&name);
            }
            // A range no longer in the definitions shows the defaults
            if self.selected.as_ref().is_some_and(|name| !loaded.names.contains(name)) {
                self.selected = None;
            }
            if self.selected.is_some() {
                self.charted = self.selected.clone();
            }
            if self.charted.as_ref().is_none_or(|name| !loaded.names.contains(name)) {
                self.charted = loaded.names.first().cloned();
            }
            egui::Panel::left("settings")
                .resizable(true)
                .default_size(420f32)
                .show(ui, |ui| {
                    // Content wider than the panel scrolls rather than
                    // widening it
                    egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
                        crate::edit::show_entry(ui, &mut self.document, self.selected.as_deref(), loaded);
                    });
                });
        }
        self.preview_hovered = None;
        if self.show_preview
            && let Some(loaded) = &self.loaded
        {
            let width = ui.available_width() * 0.4;
            let mut hovered = None;
            egui::Panel::right("preview")
                .resizable(true)
                .default_size(width)
                .show(ui, |ui| {
                    let cells = match self.fades.is_ok() {
                        true => self.cells.as_slice(),
                        false => &[],
                    };
                    hovered = crate::preview::show_preview(ui, &mut self.preview, loaded, cells, self.generation).hovered;
                });
            self.preview_hovered = hovered;
        }
        egui::CentralPanel::default().show(ui, |ui| self.show_centre(ui));
        let held = ui.input(|input| input.pointer.any_down());
        self.history.record(&start, &self.document, held);
        if self.document != start {
            self.apply_document_change();
        }
        let ctx = ui.ctx().clone();
        self.show_pending(&ctx);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, PATHS_KEY, &self.get_paths());
    }
}
