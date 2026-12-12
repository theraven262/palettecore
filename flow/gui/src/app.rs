//! The window: a start screen, or the open pipeline; opening and creating
//! pipelines

use std::collections::HashMap;
use std::path::PathBuf;

use eframe::egui::{self, Color32, Key, KeyboardShortcut, Modifiers};
use pal_flow::pipeline::Pipeline;

use crate::document::Document;

/// Where the pipeline open last is remembered between runs
const PIPELINE_KEY: &str = "pipeline";

const OPEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const NEW: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::N);
const ERROR_COLOR: Color32 = Color32::from_rgb(230, 90, 90);
const WARNING_COLOR: Color32 = Color32::from_rgb(230, 180, 80);

/// A pipeline file to open once unsaved edits are dealt with
struct PendingOpen {
    path: PathBuf,
}

pub struct App {
    document: Option<Document>,
    pending: Option<PendingOpen>,
    problem: Option<String>,
    /// Shown while no pipeline is open
    title_reset: bool,
}

impl App {
    /// Opens `pipeline` with parameter values when given, otherwise the
    /// pipeline open last, if its file still exists
    pub fn new(
        storage: Option<&dyn eframe::Storage>,
        pipeline: Option<PathBuf>,
        params: HashMap<String, String>,
    ) -> Self {
        let remembered = || {
            storage
                .and_then(|storage| eframe::get_value::<Option<PathBuf>>(storage, PIPELINE_KEY))
                .flatten()
                .filter(|path| path.is_file())
        };
        App {
            document: pipeline.or_else(remembered).map(|path| Document::new(path, params)),
            pending: None,
            problem: None,
            title_reset: false,
        }
    }

    /// Opens `path`, first asking about unsaved edits
    fn request_open(&mut self, path: PathBuf) {
        match self.document.as_ref().is_some_and(Document::is_dirty) {
            true => self.pending = Some(PendingOpen { path }),
            false => self.open(path),
        }
    }

    fn open(&mut self, path: PathBuf) {
        self.pending = None;
        self.problem = None;
        self.document = Some(Document::new(path, HashMap::new()));
    }

    fn choose_open(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("pipeline", &["ron"])
            .pick_file()
        {
            self.request_open(path);
        }
    }

    /// Asks where the new pipeline goes first: its paths are relative to
    /// its file
    fn choose_new(&mut self) {
        let Some(mut path) = rfd::FileDialog::new()
            .add_filter("pipeline", &["ron"])
            .set_file_name("pipeline.ron")
            .save_file()
        else {
            return;
        };
        if path.extension().is_none() {
            path.set_extension("ron");
        }
        let created = Pipeline::parse(r#"Pipeline(palette: (image: "", ranges: ""), nodes: {}, outputs: {})"#)
            .and_then(|pipeline| pipeline.create_text())
            .and_then(|text| {
                std::fs::write(&path, text).map_err(|error| format!("cannot write {}: {error}", path.display()))
            });
        match created {
            Ok(()) => self.request_open(path),
            Err(problem) => self.problem = Some(problem),
        }
    }

    fn show_menu(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("New…").on_hover_text("Ctrl+N").clicked() {
                self.choose_new();
            }
            if ui.button("Open…").on_hover_text("Ctrl+O").clicked() {
                self.choose_open();
            }
            if let Some(problem) = &self.problem {
                ui.colored_label(ERROR_COLOR, problem);
            }
        });
        let Some(path) = self.pending.as_ref().map(|pending| pending.path.clone()) else {
            return;
        };
        let name = path.display().to_string();
        let mut answer = None;
        ui.horizontal(|ui| {
            ui.colored_label(WARNING_COLOR, format!("You have unsaved edits. Open {name} anyway?"));
            if ui.button("Save, then open").clicked() {
                answer = Some(true);
            }
            if ui.button("Discard edits").clicked() {
                answer = Some(false);
            }
            if ui.button("Cancel").clicked() {
                self.pending = None;
            }
        });
        if let Some(save_first) = answer {
            let saved = !save_first || self.document.as_mut().is_some_and(Document::save);
            if saved {
                self.open(path);
            }
        }
    }

    fn show_start(&mut self, ui: &mut egui::Ui) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() / 3f32);
            ui.heading("flow");
            ui.weak("Indexed texture pipelines over one palette");
            ui.add_space(16f32);
            if ui.button("New pipeline…").clicked() {
                self.choose_new();
            }
            if ui.button("Open pipeline…").clicked() {
                self.choose_open();
            }
            ui.add_space(8f32);
            ui.weak("A new pipeline asks where to save it first: the paths it uses are relative to its file.");
        });
    }
}

impl eframe::App for App {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let pipeline = self.document.as_ref().map(|document| document.get_pipeline_path().to_path_buf());
        eframe::set_value(storage, PIPELINE_KEY, &pipeline);
    }

    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if ctx.input_mut(|input| input.consume_shortcut(&OPEN)) {
            self.choose_open();
        }
        if ctx.input_mut(|input| input.consume_shortcut(&NEW)) {
            self.choose_new();
        }
        match &mut self.document {
            Some(document) => {
                document.logic(ctx);
                self.title_reset = false;
            }
            None if !self.title_reset => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Title("flow".to_string()));
                self.title_reset = true;
            }
            None => (),
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::Panel::top("menu").show(ui, |ui| self.show_menu(ui));
        match &mut self.document {
            Some(document) => document.show(ui),
            None => {
                egui::CentralPanel::default().show(ui, |ui| self.show_start(ui));
            }
        }
    }
}
