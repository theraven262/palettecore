//! The viewer window: node list, preview with pixel inspector, parameters

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use eframe::egui::{
    self, Color32, ColorImage, Pos2, Rect, RichText, Sense, Stroke, TextureHandle, TextureOptions,
    Vec2,
};
use recolor::pipeline::{NodeError, Pipeline, Session, Value};

/// How often files are checked for changes
const POLL_INTERVAL: Duration = Duration::from_millis(250);
const THUMBNAIL_SIZE: f32 = 40f32;
const MAX_ZOOM: usize = 64;
/// Color of set mask pixels drawn over an image
const OVERLAY_COLOR: [u8; 4] = [255, 0, 255, 120];
const ERROR_COLOR: Color32 = Color32::from_rgb(230, 90, 90);

/// GPU copies of a node's result
struct Textures {
    view: TextureHandle,
    /// Translucent version of a mask, for drawing over images
    overlay: Option<TextureHandle>,
    width: usize,
    height: usize,
}

pub struct App {
    pipeline_path: PathBuf,
    /// Modification time and length of the pipeline file when last read
    pipeline_stamp: Option<(Option<SystemTime>, u64)>,
    /// The last pipeline that loaded without problems
    pipeline: Option<Pipeline>,
    order: Vec<String>,
    /// Problems of the pipeline file as it is now; the previous pipeline
    /// stays on screen meanwhile
    load_problems: Vec<String>,
    evaluation_problem: Option<String>,
    params: BTreeMap<String, String>,
    session: Session,
    textures: HashMap<String, Textures>,
    selected: Option<String>,
    overlay: Option<String>,
    zoom: usize,
    fit_requested: bool,
    /// Pixel under the pointer in the preview, from the previous frame
    hovered: Option<(usize, usize)>,
    last_poll: Option<Instant>,
}

impl App {
    pub fn new(pipeline_path: PathBuf, params: HashMap<String, String>) -> Self {
        let pipeline_path = std::path::absolute(&pipeline_path).unwrap_or(pipeline_path);
        let base_dir = pipeline_path.parent().map(Path::to_path_buf).unwrap_or_default();
        App {
            pipeline_path,
            pipeline_stamp: None,
            pipeline: None,
            order: vec![],
            load_problems: vec![],
            evaluation_problem: None,
            params: params.into_iter().collect(),
            session: Session::new(&base_dir),
            textures: HashMap::new(),
            selected: None,
            overlay: None,
            zoom: 1,
            fit_requested: true,
            hovered: None,
            last_poll: None,
        }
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
        let stamp = std::fs::metadata(&self.pipeline_path)
            .ok()
            .map(|metadata| (metadata.modified().ok(), metadata.len()));
        if stamp.is_some() && stamp == self.pipeline_stamp {
            return;
        }
        self.pipeline_stamp = stamp;
        let pipeline = match Pipeline::load(&self.pipeline_path) {
            Ok(pipeline) => pipeline,
            Err(problem) => {
                self.load_problems = vec![problem];
                return;
            }
        };
        // Every node is shown, not only those the outputs need
        let nodes: Vec<String> = pipeline.nodes.keys().cloned().collect();
        match pipeline.check_structure(&nodes) {
            Ok(structure) => {
                self.order = structure.order;
                for param in &pipeline.params {
                    self.params.entry(param.clone()).or_default();
                }
                if !self.selected.as_ref().is_some_and(|node| pipeline.nodes.contains_key(node)) {
                    self.selected = pipeline
                        .outputs
                        .keys()
                        .next()
                        .or(self.order.last())
                        .cloned();
                    self.fit_requested = true;
                }
                if !self.overlay.as_ref().is_some_and(|node| pipeline.nodes.contains_key(node)) {
                    self.overlay = None;
                }
                self.pipeline = Some(pipeline);
                self.load_problems.clear();
            }
            Err(problems) => self.load_problems = problems,
        }
    }

    fn evaluate(&mut self, ctx: &egui::Context) {
        let Some(pipeline) = &self.pipeline else {
            return;
        };
        let params = self
            .params
            .iter()
            .filter(|(name, value)| pipeline.params.contains(name) && !value.is_empty())
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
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
            match (&self.pipeline, self.load_problems.is_empty()) {
                (_, false) => ui.colored_label(ERROR_COLOR, "has problems; showing the last working version"),
                (Some(pipeline), true) => ui.weak(format!("{} nodes", pipeline.nodes.len())),
                (None, true) => ui.weak("loading"),
            };
        });
        let declared: Vec<String> = self
            .pipeline
            .as_ref()
            .map(|pipeline| pipeline.params.clone())
            .unwrap_or_default();
        if !declared.is_empty() {
            egui::Grid::new("params").num_columns(2).show(ui, |ui| {
                for param in declared {
                    ui.label(&param);
                    let value = self.params.entry(param).or_default();
                    let edit = egui::TextEdit::singleline(value)
                        .desired_width(f32::INFINITY)
                        .hint_text("path");
                    if ui.add(edit).changed() {
                        // Evaluate on the next frame instead of waiting
                        self.last_poll = None;
                    }
                    ui.end_row();
                }
            });
        }
        for problem in self.load_problems.iter().chain(&self.evaluation_problem) {
            ui.colored_label(ERROR_COLOR, problem);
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
            self.fit_requested = true;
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
        let Some(node) = self.selected.clone() else {
            ui.weak("no node selected");
            return;
        };
        if let Some(Err(error)) = self.session.get_result(&node) {
            ui.colored_label(ERROR_COLOR, format!("{node}: {error}"));
            return;
        }
        let Some(textures) = self.textures.get(&node) else {
            ui.weak("no result yet");
            return;
        };
        let (width, height) = (textures.width, textures.height);
        self.show_preview_toolbar(ui, &node, width, height);

        let available = ui.available_size();
        if self.fit_requested {
            let fit = (available.x / width as f32).min(available.y / height as f32).floor();
            self.zoom = (fit as usize).clamp(1, MAX_ZOOM);
            self.fit_requested = false;
        }
        let zoom = self.zoom;
        let textures = &self.textures[&node];
        let overlay = self
            .overlay
            .as_ref()
            .and_then(|mask| self.textures.get(mask))
            .filter(|mask| mask.width == width && mask.height == height)
            .and_then(|mask| mask.overlay.as_ref());

        let mut hovered = None;
        let mut zoom_step = 0;
        egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
            let size = Vec2::new((width * zoom) as f32, (height * zoom) as f32);
            let (rect, response) = ui.allocate_exact_size(size, Sense::hover());
            let painter = ui.painter_at(rect);
            paint_checkerboard(&painter, rect);
            paint_texture(&painter, &textures.view, rect);
            if let Some(overlay) = overlay {
                paint_texture(&painter, overlay, rect);
            }
            if let Some(pointer) = response.hover_pos() {
                let x = ((pointer.x - rect.min.x) / zoom as f32) as usize;
                let y = ((pointer.y - rect.min.y) / zoom as f32) as usize;
                if x < width && y < height {
                    hovered = Some((x, y));
                    if zoom >= 4 {
                        let min = rect.min + Vec2::new((x * zoom) as f32, (y * zoom) as f32);
                        let pixel = Rect::from_min_size(min, Vec2::splat(zoom as f32));
                        painter.rect_stroke(
                            pixel,
                            0f32,
                            Stroke::new(1f32, Color32::WHITE),
                            egui::StrokeKind::Inside,
                        );
                    }
                }
                // Ctrl + scroll zooms
                let delta = ui.input(|input| input.zoom_delta());
                zoom_step = match delta {
                    delta if delta > 1f32 => 1,
                    delta if delta < 1f32 => -1,
                    _ => 0,
                };
            }
        });
        self.hovered = hovered;
        self.zoom = self.zoom.saturating_add_signed(zoom_step).clamp(1, MAX_ZOOM);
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
        ui.horizontal(|ui| {
            if ui.button("−").clicked() {
                self.zoom = self.zoom.saturating_sub(1).max(1);
            }
            ui.label(format!("{}×", self.zoom));
            if ui.button("+").clicked() {
                self.zoom = (self.zoom + 1).min(MAX_ZOOM);
            }
            if ui.button("Fit").clicked() {
                self.fit_requested = true;
            }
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

    fn show_inspector(&self, ui: &mut egui::Ui) {
        let (Some(pipeline), Some(node)) = (&self.pipeline, &self.selected) else {
            return;
        };
        let Some(op) = pipeline.nodes.get(node) else {
            return;
        };
        ui.heading(node);
        ui.label(RichText::new(format!("{op:#?}")).monospace().small());
        ui.separator();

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

fn paint_texture(painter: &egui::Painter, texture: &TextureHandle, rect: Rect) {
    let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1f32, 1f32));
    painter.image(texture.id(), rect, uv, Color32::WHITE);
}

/// Shows transparency
fn paint_checkerboard(painter: &egui::Painter, rect: Rect) {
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

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll(ctx);
        // Keep polling files while idle
        ctx.request_repaint_after(POLL_INTERVAL);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        egui::Panel::top("header").show(ui, |ui| self.show_header(ui));
        egui::Panel::left("nodes")
            .resizable(true)
            .default_size(280f32)
            .show(ui, |ui| self.show_nodes(ui));
        egui::Panel::right("inspector")
            .resizable(true)
            .default_size(260f32)
            .show(ui, |ui| {
                egui::ScrollArea::vertical().show(ui, |ui| self.show_inspector(ui));
            });
        egui::CentralPanel::default().show(ui, |ui| self.show_preview(ui));
    }
}
