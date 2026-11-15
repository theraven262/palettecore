//! Window state: the palette and its ranges, loaded from files and reloaded
//! when they change on disk

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use dpal::LoadedImage;
use dpal::color_palette::{PaletteConstructionError, PaletteError, RangeDefinition, RangeSet};
use eframe::egui::{self, Color32};

const POLL_INTERVAL: Duration = Duration::from_millis(250);
pub const ERROR_COLOR: Color32 = Color32::from_rgb(230, 90, 90);
/// Columns of the palette grid
pub const COLUMNS: usize = 16;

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

/// What a view hands back: the hovered index and a range picked by a click
#[derive(Default)]
pub struct Interaction {
    pub hovered: Option<usize>,
    pub picked: Option<Pick>,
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

    pub fn describe(&self, index: usize) -> String {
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
        format!(
            "index {index} · lightness {:.1} · #{red:02x}{green:02x}{blue:02x} · {}",
            swatch.lightness,
            match ranges.is_empty() {
                true => "no range".to_string(),
                false => ranges.join(", "),
            }
        )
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
    /// Why the file could not be read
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

pub struct App {
    palette: Watched,
    ranges: Watched,
    model: Model,
    /// Problems `RangeSet` finds in the definitions
    problems: Vec<String>,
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
                show_lightness: true,
                show_indices: false,
                dim_extensions: false,
            },
            problems: vec![],
            hovered: None,
            last_poll: Instant::now(),
        };
        app.palette.path = palette.map(|path| std::path::absolute(&path).unwrap_or(path));
        app.ranges.path = ranges.map(|path| std::path::absolute(&path).unwrap_or(path));
        app.load_palette();
        app.load_ranges();
        app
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
            Err(error) => self.ranges.problem = Some(error.to_string()),
        }
        let count = self.model.definitions.len();
        if self.model.selected.is_some_and(|range| range >= count) {
            self.model.selected = None;
        }
        self.model.compared.retain(|range| *range < count);
        if self.model.selected.is_none() && count > 0 {
            self.model.selected = Some(0);
        }
        self.check_ranges();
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
        self.problems = match (&self.ranges.path, len) {
            (Some(path), 1..) if self.ranges.problem.is_none() => match RangeSet::load(path, len) {
                Ok(_) => vec![],
                Err(PaletteConstructionError::InvalidDefinition { problems }) => problems,
                Err(error) => vec![PaletteError::from(error).to_string()],
            },
            _ => vec![],
        };
    }

    /// Reloads files changed by another program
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
            self.load_ranges();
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
            if ui.button(format!("Ranges: {}", self.ranges.get_name())).clicked()
                && let Some(path) = rfd::FileDialog::new().add_filter("ranges", &["ranges"]).pick_file()
            {
                self.ranges.path = Some(path);
                self.load_ranges();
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
    }

    fn show_side(&mut self, ui: &mut egui::Ui, interaction: &mut Interaction) {
        if self.model.swatches.is_empty() {
            ui.weak("Open a palette image.");
            return;
        }
        merge(interaction, crate::grid::show_grid(ui, &self.model));
        ui.add_space(6f32);
        match self.hovered {
            Some(index) => ui.label(self.model.describe(index)),
            None => ui.weak("point at a color to inspect it"),
        };
        ui.separator();
        match (self.ranges.path.is_some(), self.problems.is_empty()) {
            (false, _) => {
                ui.weak("Open range definitions.");
            }
            (true, true) => {
                ui.label("Ranges are valid: every index belongs to exactly one range.");
            }
            (true, false) => {
                ui.colored_label(ERROR_COLOR, format!("{} problems", self.problems.len()));
                egui::ScrollArea::vertical().show(ui, |ui| {
                    for problem in &self.problems {
                        ui.colored_label(ERROR_COLOR, problem);
                    }
                });
            }
        }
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
    }
}

fn merge(into: &mut Interaction, from: Interaction) {
    into.hovered = into.hovered.or(from.hovered);
    if from.picked.is_some() {
        into.picked = from.picked;
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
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
    }
}
