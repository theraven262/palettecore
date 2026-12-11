//! Window state: files loaded, the mapping saved and reloaded, the history
//! of edits, and the panels

use std::path::PathBuf;
use std::time::{Duration, Instant};

use palettecore::color_palette::StoredMapping;
use palettecore_widgets::{History, Swatch, Watched, show_fixed_rows, show_palette_grid};
use eframe::egui::{self, Color32, Key, KeyboardShortcut, Modifiers, Sense, Stroke, StrokeKind, Vec2};
use serde::{Deserialize, Serialize};

use crate::Cli;
use crate::graph::{GraphAction, OVERRIDE_COLOR, WARNING_COLOR};
use crate::model::{Focus, Model, Side};
use crate::preview::Preview;

const POLL_INTERVAL: Duration = Duration::from_millis(250);
const ERROR_COLOR: Color32 = Color32::from_rgb(230, 90, 90);
const UNMAPPED_COLOR: Color32 = Color32::from_rgb(255, 0, 255);
const SAVE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::S);
const UNDO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Z);
const REDO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::Z);
const REDO_Y: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Y);
const IMAGE_EXTENSIONS: [&str; 4] = ["png", "bmp", "gif", "tga"];
const PATHS_KEY: &str = "paths";

/// The files last open, remembered between runs
#[derive(Serialize, Deserialize, Default, Clone)]
struct Paths {
    source_palette: Option<PathBuf>,
    source_ranges: Option<PathBuf>,
    target_palette: Option<PathBuf>,
    target_ranges: Option<PathBuf>,
    mapping: Option<PathBuf>,
    /// Texture files and folders
    #[serde(default)]
    textures: Vec<PathBuf>,
}

/// Which colors the palette grid shows
#[derive(Clone, Copy, PartialEq)]
enum GridView {
    Source,
    Transformed,
    /// Each source index with the target color it maps to
    Result,
    Target,
}

/// What waits for unsaved edits to be saved or discarded
enum Pending {
    Close,
    Open(PathBuf),
    New,
    Reload,
}

pub struct App {
    source_palette: Watched,
    source_ranges: Watched,
    target_palette: Watched,
    target_ranges: Watched,
    mapping: Watched,
    /// Why a palette could not be loaded with its ranges
    source_problem: Option<String>,
    target_problem: Option<String>,
    model: Model,
    /// The mapping as in its file
    saved: StoredMapping,
    history: History<StoredMapping>,
    focus: Option<Focus>,
    focus_in_preview: bool,
    /// The source color picked in the graph to override
    armed: Option<usize>,
    grid_view: GridView,
    preview: Preview,
    /// The mapping changed on disk while there were unsaved edits
    changed_on_disk: bool,
    pending: Option<Pending>,
    closing: bool,
    title: String,
    last_poll: Instant,
}

fn get_mark(dirty: bool) -> &'static str {
    match dirty {
        true => " *",
        false => "",
    }
}

fn choose_file(name: &str, extensions: &[&str]) -> Option<PathBuf> {
    rfd::FileDialog::new().add_filter(name, extensions).pick_file()
}

impl App {
    pub fn new(storage: Option<&dyn eframe::Storage>, cli: Cli) -> Self {
        let remembered: Paths = storage
            .and_then(|storage| eframe::get_value(storage, PATHS_KEY))
            .unwrap_or_default();
        let given = cli.source_palette.is_some()
            || cli.source_ranges.is_some()
            || cli.target_palette.is_some()
            || cli.target_ranges.is_some()
            || cli.mapping.is_some();
        // Files given on the command line replace those remembered
        let paths = match given {
            true => Paths {
                source_palette: cli.source_palette,
                source_ranges: cli.source_ranges,
                target_palette: cli.target_palette,
                target_ranges: cli.target_ranges,
                mapping: cli.mapping,
                textures: cli.texture,
            },
            false if !cli.texture.is_empty() => Paths {
                textures: cli.texture,
                ..remembered
            },
            false => remembered,
        };
        let mut app = App {
            source_palette: Watched::new(paths.source_palette),
            source_ranges: Watched::new(paths.source_ranges),
            target_palette: Watched::new(paths.target_palette),
            target_ranges: Watched::new(paths.target_ranges),
            mapping: Watched::new(None),
            source_problem: None,
            target_problem: None,
            model: Model::new(),
            saved: StoredMapping::default(),
            history: History::default(),
            focus: None,
            focus_in_preview: false,
            armed: None,
            grid_view: GridView::Result,
            preview: Preview::new(),
            changed_on_disk: false,
            pending: None,
            closing: false,
            title: String::new(),
            last_poll: Instant::now(),
        };
        app.load_side(true);
        app.load_side(false);
        let model = &app.model;
        app.preview.files.add(paths.textures, &|path: &std::path::Path| crate::preview::read_texture(path, model));
        if let Some(path) = paths.mapping {
            app.open_mapping(path);
        }
        app
    }

    fn get_paths(&self) -> Paths {
        Paths {
            source_palette: self.source_palette.path.clone(),
            source_ranges: self.source_ranges.path.clone(),
            target_palette: self.target_palette.path.clone(),
            target_ranges: self.target_ranges.path.clone(),
            mapping: self.mapping.path.clone(),
            textures: self.preview.files.get_paths(),
        }
    }

    fn is_dirty(&self) -> bool {
        self.model.edit != self.saved
    }

    /// Loads the source or target palette with its ranges, once both are
    /// chosen
    fn load_side(&mut self, source: bool) {
        let (palette, ranges) = match source {
            true => (&mut self.source_palette, &mut self.source_ranges),
            false => (&mut self.target_palette, &mut self.target_ranges),
        };
        palette.update_modified();
        ranges.update_modified();
        let loaded = match (&palette.path, &ranges.path) {
            (Some(palette), Some(ranges)) => Some(Side::load(palette, ranges)),
            _ => None,
        };
        let (side, problem) = match loaded {
            Some(Ok(side)) => (Some(side), None),
            Some(Err(problem)) => (None, Some(problem)),
            None => (None, None),
        };
        match source {
            true => {
                self.model.source = side;
                self.source_problem = problem;
            }
            false => {
                self.model.target = side;
                self.target_problem = problem;
            }
        }
        self.model.update();
        if source {
            self.load_texture();
        }
    }

    /// Reads the textures again against the source palette
    fn load_texture(&mut self) {
        let model = &self.model;
        self.preview.files.reload(&|path: &std::path::Path| crate::preview::read_texture(path, model));
    }

    fn open_mapping(&mut self, path: PathBuf) {
        self.mapping.path = Some(path.clone());
        self.mapping.update_modified();
        self.changed_on_disk = false;
        match StoredMapping::load(&path).map_err(|error| error.to_string()) {
            Ok(stored) => {
                self.model.edit = stored;
                self.saved = self.model.edit.clone();
                self.mapping.problem = None;
            }
            Err(problem) => self.mapping.problem = Some(problem),
        }
        self.history.clear();
        self.model.update();
    }

    fn create_mapping(&mut self) {
        self.mapping = Watched::default();
        self.model.edit = StoredMapping::default();
        self.saved = StoredMapping::default();
        self.changed_on_disk = false;
        self.history.clear();
        self.model.update();
    }

    /// Saves the mapping, asking where when `choose` or when it has no
    /// file yet; false when it was not saved
    fn save_mapping(&mut self, choose: bool) -> bool {
        let path = match (&self.mapping.path, choose) {
            (Some(path), false) => Some(path.clone()),
            _ => {
                let mut dialog = rfd::FileDialog::new().add_filter("mapping", &["map"]);
                if let Some(directory) = self.mapping.path.as_ref().and_then(|path| path.parent()) {
                    dialog = dialog.set_directory(directory);
                }
                dialog.set_file_name(self.mapping.get_name().replace("none", "mapping.map")).save_file()
            }
        };
        let Some(path) = path else {
            return false;
        };
        match self.model.edit.save(&path) {
            Ok(()) => {
                self.mapping.path = Some(path);
                self.mapping.update_modified();
                self.mapping.problem = None;
                self.saved = self.model.edit.clone();
                        self.changed_on_disk = false;
                true
            }
            Err(error) => {
                self.mapping.problem = Some(format!("cannot save {}: {error}", path.display()));
                false
            }
        }
    }

    fn apply_history(&mut self, redo: bool) {
        let current = self.model.edit.clone();
        let snapshot = match redo {
            true => self.history.apply_redo(current),
            false => self.history.apply_undo(current),
        };
        if let Some(snapshot) = snapshot {
            self.model.edit = snapshot;
            self.model.update();
        }
    }

    /// Reloads files changed by another program, keeping unsaved edits
    fn poll(&mut self) {
        if self.last_poll.elapsed() < POLL_INTERVAL {
            return;
        }
        self.last_poll = Instant::now();
        if self.source_palette.has_changed() || self.source_ranges.has_changed() {
            self.load_side(true);
        } else {
            let model = &self.model;
            self.preview.files.poll(&|path: &std::path::Path| crate::preview::read_texture(path, model));
        }
        if self.target_palette.has_changed() || self.target_ranges.has_changed() {
            self.load_side(false);
        }
        if self.mapping.has_changed() {
            match self.is_dirty() {
                true => {
                    self.mapping.update_modified();
                    self.changed_on_disk = true;
                }
                false => {
                    if let Some(path) = self.mapping.path.clone() {
                        self.open_mapping(path);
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
            Pending::Open(path) => self.open_mapping(path),
            Pending::New => self.create_mapping(),
            Pending::Reload => {
                if let Some(path) = self.mapping.path.clone() {
                    self.open_mapping(path);
                }
            }
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.input_mut(|input| input.consume_shortcut(&SAVE)) {
            self.save_mapping(false);
        }
        if !ctx.egui_wants_keyboard_input() {
            if ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape)) {
                self.armed = None;
            }
            if ctx.input_mut(|input| input.consume_shortcut(&REDO) || input.consume_shortcut(&REDO_Y)) {
                self.apply_history(true);
            } else if ctx.input_mut(|input| input.consume_shortcut(&UNDO)) {
                self.apply_history(false);
            }
        }
    }

    /// A palette image and its ranges
    fn show_side_files(&mut self, ui: &mut egui::Ui, source: bool) {
        let (label, palette, ranges) = match source {
            true => ("Source", &mut self.source_palette, &mut self.source_ranges),
            false => ("Target", &mut self.target_palette, &mut self.target_ranges),
        };
        ui.label(label);
        let mut changed = false;
        if ui.button(format!("Palette: {}", palette.get_name())).clicked()
            && let Some(path) = choose_file("image", &IMAGE_EXTENSIONS)
        {
            palette.path = Some(path);
            changed = true;
        }
        if ui.button(format!("Ranges: {}", ranges.get_name())).clicked()
            && let Some(path) = choose_file("ranges", &["ranges"])
        {
            ranges.path = Some(path);
            changed = true;
        }
        if changed {
            self.load_side(source);
        }
    }

    fn show_top(&mut self, ui: &mut egui::Ui) {
        ui.horizontal_wrapped(|ui| {
            self.show_side_files(ui, true);
            ui.separator();
            self.show_side_files(ui, false);
        });
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("Mapping: {}{}", self.mapping.get_name(), get_mark(self.is_dirty())));
            if ui.button("New").clicked() {
                self.request(Pending::New);
            }
            if ui.button("Open").clicked()
                && let Some(path) = choose_file("mapping", &["map"])
            {
                self.request(Pending::Open(path));
            }
            if ui.button("Save").on_hover_text("Ctrl+S").clicked() {
                self.save_mapping(false);
            }
            if ui.button("Save as").clicked() {
                self.save_mapping(true);
            }
            ui.separator();
            if ui.add_enabled(self.history.can_undo(), egui::Button::new("Undo")).on_hover_text("Ctrl+Z").clicked() {
                self.apply_history(false);
            }
            if ui.add_enabled(self.history.can_redo(), egui::Button::new("Redo")).on_hover_text("Ctrl+Shift+Z").clicked() {
                self.apply_history(true);
            }
            ui.separator();
            ui.label("Numbers:");
            ui.checkbox(&mut self.model.numbers.lightness, "Lightness");
            ui.checkbox(&mut self.model.numbers.indices, "Indices");
            ui.separator();
            ui.checkbox(&mut self.model.show_before, "Before transforms")
                .on_hover_text("mark in the graph where source colors were before the transforms");
        });
        let problems = [
            &self.source_problem,
            &self.target_problem,
            &self.mapping.problem,
            &self.source_palette.problem,
            &self.target_palette.problem,
        ];
        for problem in problems.into_iter().flatten() {
            ui.colored_label(ERROR_COLOR, problem);
        }
        if self.changed_on_disk {
            ui.horizontal(|ui| {
                ui.colored_label(
                    ERROR_COLOR,
                    format!("{} changed on disk; your unsaved edits are kept", self.mapping.get_name()),
                );
                if ui.button("Reload from disk").clicked() {
                    self.request(Pending::Reload);
                }
            });
        }
    }

    fn show_edit(&mut self, ui: &mut egui::Ui) {
        crate::edit::show_transforms(ui, &mut self.model);
        ui.separator();
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            crate::edit::show_pairs(ui, &mut self.model);
            let problems: Vec<&String> = self
                .model
                .mapped
                .iter()
                .flat_map(|mapped| &mapped.problems)
                .filter(|problem| !problem.ends_with("is not mapped"))
                .collect();
            for problem in problems {
                ui.colored_label(WARNING_COLOR, problem);
            }
        });
    }

    /// The colors of the view chosen, with the focus outlined; returns
    /// the color pointed at
    fn show_grid(&mut self, ui: &mut egui::Ui) -> Option<Focus> {
        let (Some(source), Some(target), Some(mapped)) = (&self.model.source, &self.model.target, &self.model.mapped) else {
            return None;
        };
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.grid_view, GridView::Source, "Source");
            ui.selectable_value(&mut self.grid_view, GridView::Transformed, "Transformed");
            ui.selectable_value(&mut self.grid_view, GridView::Result, "Result")
                .on_hover_text("each source color as the target color it maps to");
            ui.selectable_value(&mut self.grid_view, GridView::Target, "Target");
        });
        let unmapped = Swatch {
            color: UNMAPPED_COLOR,
            lightness: 50f32,
        };
        let swatches: Vec<Swatch> = match self.grid_view {
            GridView::Source => source.swatches.clone(),
            GridView::Transformed => mapped.transformed.clone(),
            GridView::Result => mapped
                .targets
                .iter()
                .map(|index| index.map_or(unmapped, |index| target.swatches[index]))
                .collect(),
            GridView::Target => target.swatches.clone(),
        };
        let on_target = self.grid_view == GridView::Target;
        let grid = show_palette_grid(ui, &swatches, self.model.numbers, Sense::hover(), 40f32);
        let painter = ui.painter_at(grid.rect);
        let corner = |index: usize, color: Color32| {
            let cell = grid.get_cell(index);
            let size = (grid.cell * 0.22).max(4f32);
            let points = vec![cell.right_top(), cell.right_top() + Vec2::new(0f32, size), cell.right_top() - Vec2::new(size, 0f32)];
            painter.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
        };
        let lower_corner = |index: usize, color: Color32| {
            let cell = grid.get_cell(index);
            let size = (grid.cell * 0.22).max(4f32);
            let points = vec![cell.left_bottom(), cell.left_bottom() - Vec2::new(0f32, size), cell.left_bottom() + Vec2::new(size, 0f32)];
            painter.add(egui::Shape::convex_polygon(points, color, Stroke::NONE));
        };
        if !on_target {
            for (index, _) in &self.model.edit.overrides {
                if *index < swatches.len() {
                    lower_corner(*index, OVERRIDE_COLOR);
                }
            }
        }
        match on_target {
            // Colors no source color maps to
            true => (0..swatches.len())
                .filter(|index| mapped.users[*index].is_empty())
                .for_each(|index| corner(index, Color32::from_gray(110))),
            // Colors that share their target color with another color of
            // their range
            false => (0..swatches.len())
                .filter(|index| {
                    mapped.targets[*index].is_some_and(|target_index| {
                        mapped.users[target_index]
                            .iter()
                            .any(|other| *other != *index && source.owner[*other] == source.owner[*index])
                    })
                })
                .for_each(|index| corner(index, WARNING_COLOR)),
        }
        let focused = match on_target {
            true => self.model.get_focused_targets(self.focus),
            false => self.model.get_focused_sources(self.focus),
        };
        for index in focused.into_iter().filter(|index| *index < swatches.len()) {
            let cell = grid.get_cell(index);
            painter.rect_stroke(cell, 0f32, Stroke::new(3f32, Color32::BLACK), StrokeKind::Inside);
            painter.rect_stroke(cell.shrink(1f32), 0f32, Stroke::new(1.5, Color32::WHITE), StrokeKind::Inside);
        }
        ui.add_space(2f32);
        ui.weak(match on_target {
            true => "grey corner: no source color maps here",
            false => "orange corner: shares its target color with another color of its range · blue: overridden",
        });
        grid.get_hovered().map(|index| match on_target {
            true => Focus::Target(index),
            false => Focus::Source(index),
        })
    }

    fn show_palettes(&mut self, ui: &mut egui::Ui) -> Option<Focus> {
        let mut pointed = self.show_grid(ui);
        ui.add_space(4f32);
        let lines = self.model.describe(self.focus);
        show_fixed_rows(ui, 4, |ui| match lines.is_empty() {
            true => {
                ui.weak("point at a color to see where it maps");
            }
            false => {
                for line in lines {
                    ui.add(egui::Label::new(line).truncate());
                }
            }
        });
        ui.separator();
        let elsewhere = self.focus.filter(|_| !self.focus_in_preview);
        let in_preview = crate::preview::show_preview(ui, &mut self.preview, &self.model, elsewhere);
        self.focus_in_preview = in_preview.is_some();
        pointed = pointed.or(in_preview);
        pointed
    }

    fn apply_graph_action(&mut self, action: GraphAction) {
        match action {
            GraphAction::Arm(armed) => self.armed = armed,
            GraphAction::Override(source, None) => {
                self.model.edit.set_override(source, None);
                self.armed = None;
            }
            // Only to colors of the target range; elsewhere, the pick stays
            GraphAction::Override(source, Some(target)) if self.model.can_override(source, target) => {
                let natural = self.model.mapped.as_ref().and_then(|mapped| mapped.natural[source]);
                let chosen = Some(target).filter(|target| natural != Some(*target));
                self.model.edit.set_override(source, chosen);
                self.armed = None;
            }
            GraphAction::Override(..) => (),
        }
    }

    /// Asks what to do with unsaved edits before closing or replacing them
    fn show_pending(&mut self, ctx: &egui::Context) {
        if self.pending.is_none() {
            return;
        }
        let mut choice = None;
        egui::Modal::new(egui::Id::unique("unsaved")).show(ctx, |ui| {
            ui.label(format!("Unsaved edits to {}.", self.mapping.get_name()));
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
            Some(true) => self.save_mapping(false),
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
        let title = format!("prism · {}{}", self.mapping.get_name(), get_mark(self.is_dirty()));
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
        ctx.request_repaint_after(POLL_INTERVAL);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let start = self.model.edit.clone();
        egui::Panel::top("top").show(ui, |ui| self.show_top(ui));
        egui::Panel::left("edit")
            .resizable(true)
            .default_size(440f32)
            .show(ui, |ui| self.show_edit(ui));
        let mut pointed = None;
        egui::Panel::right("palettes")
            .resizable(true)
            .default_size(520f32)
            .show(ui, |ui| pointed = self.show_palettes(ui));
        egui::CentralPanel::default().show(ui, |ui| {
            let in_graph = crate::graph::show_graph(ui, &self.model, self.focus, self.armed);
            pointed = pointed.or(in_graph.hovered);
            if let Some(action) = in_graph.action {
                self.apply_graph_action(action);
            }
        });
        self.focus = pointed;
        let held = ui.input(|input| input.pointer.any_down());
        let now = self.model.edit.clone();
        self.history.record(&start, &now, held);
        if now != start {
            self.model.update();
        }
        let ctx = ui.ctx().clone();
        self.show_pending(&ctx);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, PATHS_KEY, &self.get_paths());
    }
}
