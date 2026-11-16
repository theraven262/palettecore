//! A texture or screenshot drawn with the colors shown, to judge edits on
//! real images

use dpal::palette_edit::{IndexSource, PreviewImage};
use eframe::egui::{
    self, Color32, ColorImage, Pos2, Rect, Sense, Stroke, StrokeKind, TextureFilter, TextureHandle,
    TextureOptions, Vec2,
};

use crate::model::{Interaction, Model, Pick};

const MIN_ZOOM: f32 = 1f32 / 16f32;
const MAX_ZOOM: f32 = 32f32;
const UNMATCHED_COLOR: Color32 = Color32::from_rgb(255, 0, 255);
const FADED_COLOR: Color32 = Color32::from_gray(40);

/// What the drawn texture was made from
#[derive(PartialEq)]
struct Drawn {
    colors: Vec<Color32>,
    /// Range whose pixels alone are shown at full color
    range: Option<usize>,
    /// Index whose pixels alone are shown at full color
    index: Option<usize>,
    mark_unmatched: bool,
}

pub struct Preview {
    pub image: Option<PreviewImage>,
    texture: Option<(TextureHandle, Drawn)>,
    zoom: f32,
    fit_requested: bool,
    /// Fade the pixels of every range but the selected one
    pub only_selected: bool,
    /// Fade every pixel but those of the color hovered elsewhere
    pub follow_hovered: bool,
    pub mark_unmatched: bool,
}

impl Preview {
    pub fn new() -> Self {
        Preview {
            image: None,
            texture: None,
            zoom: 1f32,
            fit_requested: true,
            only_selected: false,
            follow_hovered: true,
            mark_unmatched: true,
        }
    }

    /// Shows a newly read image, fitted to the view
    pub fn set_image(&mut self, image: Option<PreviewImage>) {
        let resized = match (&self.image, &image) {
            (Some(old), Some(new)) => (old.width, old.height) != (new.width, new.height),
            _ => true,
        };
        self.image = image;
        self.texture = None;
        if resized {
            self.fit_requested = true;
        }
    }

    fn update_texture(&mut self, ctx: &egui::Context, model: &Model, drawn: Drawn) {
        let Some(image) = &self.image else {
            return;
        };
        if self.texture.as_ref().is_some_and(|(_, old)| *old == drawn) {
            return;
        }
        let core = drawn.range.and_then(|range| model.definitions.get(range)).map(|range| &range.core);
        let pixels: Vec<Color32> = image
            .indices
            .iter()
            .zip(&image.unmatched)
            .map(|(index, unmatched)| {
                let Some(index) = index else {
                    return Color32::TRANSPARENT;
                };
                if *unmatched && drawn.mark_unmatched {
                    return UNMATCHED_COLOR;
                }
                let color = drawn.colors.get(*index).copied().unwrap_or(UNMATCHED_COLOR);
                let shown = match drawn.index {
                    Some(highlighted) => highlighted == *index,
                    None => core.is_none_or(|core| core.contains(index)),
                };
                match shown {
                    true => color,
                    false => color.lerp_to_gamma(FADED_COLOR, 0.85),
                }
            })
            .collect();
        let color_image = ColorImage::new([image.width, image.height], pixels);
        let options = TextureOptions {
            minification: TextureFilter::Linear,
            ..TextureOptions::NEAREST
        };
        let texture = ctx.load_texture("preview", color_image, options);
        self.texture = Some((texture, drawn));
    }

    fn change_zoom(&mut self, larger: bool) {
        self.zoom = match (larger, self.zoom >= 1f32) {
            (true, true) => self.zoom.floor() + 1f32,
            (true, false) => self.zoom * 2f32,
            (false, true) if self.zoom > 1f32 => self.zoom.ceil() - 1f32,
            (false, _) => self.zoom / 2f32,
        }
        .clamp(MIN_ZOOM, MAX_ZOOM);
    }
}

/// `hovered_elsewhere` is the color pointed at in another view
pub fn show_preview(
    ui: &mut egui::Ui,
    preview: &mut Preview,
    model: &Model,
    hovered_elsewhere: Option<usize>,
) -> Interaction {
    let mut interaction = Interaction::default();
    let Some(image) = &preview.image else {
        ui.weak("Open a texture or screenshot to see the colors on it.");
        return interaction;
    };
    let (width, height, source) = (image.width, image.height, image.source);
    let unmatched = image.get_unmatched_count();
    ui.horizontal_wrapped(|ui| {
        if ui.button("−").clicked() {
            preview.change_zoom(false);
        }
        ui.label(match preview.zoom >= 1f32 {
            true => format!("{}×", preview.zoom),
            false => format!("1/{}", (1f32 / preview.zoom).round()),
        });
        if ui.button("+").clicked() {
            preview.change_zoom(true);
        }
        if ui.button("Fit").clicked() {
            preview.fit_requested = true;
        }
        ui.checkbox(&mut preview.only_selected, "Selected range")
            .on_hover_text("fade the pixels of every other range");
        ui.checkbox(&mut preview.follow_hovered, "Hovered color")
            .on_hover_text("while pointing at a color in the palette, strips or chart, fade every other color");
    });
    ui.horizontal_wrapped(|ui| {
        ui.weak(format!(
            "{width}×{height} · {}",
            match source {
                IndexSource::Stored => "indices stored in the file",
                IndexSource::Matched => "indices matched by color",
            }
        ));
        if unmatched > 0 {
            ui.checkbox(&mut preview.mark_unmatched, format!("Mark {unmatched} unmatched pixels"))
                .on_hover_text("pixels whose color is in no palette entry; unmarked, they show the nearest");
        }
    });
    let drawn = Drawn {
        colors: model.swatches.iter().map(|swatch| swatch.color).collect(),
        range: model.selected.filter(|_| preview.only_selected),
        index: hovered_elsewhere.filter(|_| preview.follow_hovered),
        mark_unmatched: preview.mark_unmatched && unmatched > 0,
    };
    preview.update_texture(ui.ctx(), model, drawn);
    let (Some((texture, _)), Some(image)) = (&preview.texture, &preview.image) else {
        return interaction;
    };

    let available = ui.available_size();
    if preview.fit_requested && available.x > 0f32 && available.y > 0f32 {
        let fit = (available.x / width as f32).min(available.y / height as f32);
        preview.zoom = match fit >= 1f32 {
            true => fit.floor(),
            false => 2f32.powf(fit.log2().floor()),
        }
        .clamp(MIN_ZOOM, MAX_ZOOM);
        preview.fit_requested = false;
    }
    let zoom = preview.zoom;
    let mut zoom_step = None;
    egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
        let size = Vec2::new(width as f32, height as f32) * zoom;
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let painter = ui.painter_at(rect);
        paint_checkerboard(&painter, rect);
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1f32, 1f32));
        painter.image(texture.id(), rect, uv, Color32::WHITE);
        let Some(pointer) = response.hover_pos() else {
            return;
        };
        let (x, y) = (((pointer.x - rect.min.x) / zoom) as usize, ((pointer.y - rect.min.y) / zoom) as usize);
        if x < width && y < height {
            if zoom >= 4f32 {
                let pixel = Rect::from_min_size(rect.min + Vec2::new(x as f32, y as f32) * zoom, Vec2::splat(zoom));
                painter.rect_stroke(pixel, 0f32, Stroke::new(1f32, Color32::WHITE), StrokeKind::Inside);
            }
            if let Some(index) = image.indices[y * width + x] {
                interaction.hovered = Some(index);
                if response.clicked() {
                    interaction.clicked = Some(index);
                    if let Some(range) = model.owners.get(index).and_then(|owners| owners.first()) {
                        interaction.picked = Some(Pick::Select(*range));
                    }
                }
            }
        }
        // Ctrl + scroll zooms
        let delta = ui.input(|input| input.zoom_delta());
        if delta != 1f32 {
            zoom_step = Some(delta > 1f32);
        }
    });
    if let Some(larger) = zoom_step {
        preview.change_zoom(larger);
    }
    interaction
}

/// Squares behind transparent pixels
fn paint_checkerboard(painter: &egui::Painter, rect: Rect) {
    const SIZE: f32 = 8f32;
    painter.rect_filled(rect, 0f32, Color32::from_gray(90));
    let visible = rect.intersect(painter.clip_rect());
    let first_column = ((visible.min.x - rect.min.x) / SIZE).floor().max(0f32) as usize;
    let first_row = ((visible.min.y - rect.min.y) / SIZE).floor().max(0f32) as usize;
    let columns = ((visible.max.x - rect.min.x) / SIZE).ceil() as usize;
    let rows = ((visible.max.y - rect.min.y) / SIZE).ceil() as usize;
    for row in first_row..rows {
        for column in (first_column..columns).filter(|column| (column + row) % 2 == 0) {
            let square = Rect::from_min_size(rect.min + Vec2::new(column as f32, row as f32) * SIZE, Vec2::splat(SIZE));
            painter.rect_filled(square.intersect(rect), 0f32, Color32::from_gray(130));
        }
    }
}
