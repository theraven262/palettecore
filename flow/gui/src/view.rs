//! Showing an image zoomed, on its own or tiled over the whole view

use eframe::egui::{
    self, Color32, PointerButton, Pos2, Rect, Response, Sense, Stroke, StrokeKind, TextureHandle, Vec2,
};

pub const MAX_ZOOM: usize = 64;

/// Zoom and tiling, shared by every preview
pub struct ViewState {
    pub zoom: usize,
    /// Repeats the image over the whole view, to check how it tiles
    pub wrap: bool,
    /// While wrapping: where the original copy starts, from the view's top
    /// left
    pan: Vec2,
    fit_requested: bool,
}

impl Default for ViewState {
    fn default() -> Self {
        ViewState {
            zoom: 1,
            wrap: false,
            pan: Vec2::ZERO,
            fit_requested: true,
        }
    }
}

impl ViewState {
    /// Fits the image into the view on the next frame
    pub fn request_fit(&mut self) {
        self.fit_requested = true;
    }

    /// Zoom buttons, Fit and Wrap
    pub fn show_controls(&mut self, ui: &mut egui::Ui) {
        if ui.button("−").clicked() {
            self.zoom = self.zoom.saturating_sub(1).max(1);
        }
        ui.label(format!("{}×", self.zoom));
        if ui.button("+").clicked() {
            self.zoom = (self.zoom + 1).min(MAX_ZOOM);
        }
        if ui.button("Fit").clicked() {
            self.request_fit();
        }
        if ui
            .checkbox(&mut self.wrap, "Wrap")
            .on_hover_text("repeat the image over the whole view to check how it tiles; scroll or drag to move it")
            .changed()
        {
            self.request_fit();
        }
    }
}

/// Where the image is on screen this frame
pub struct Frame {
    /// Screen position of the top left of one copy of the image
    origin: Pos2,
    zoom: f32,
    width: usize,
    height: usize,
    wrap: bool,
}

impl Frame {
    /// The pixel at a screen position, counted from the copy at `origin`
    pub fn get_pixel(&self, position: Pos2) -> (i64, i64) {
        (
            ((position.x - self.origin.x) / self.zoom).floor() as i64,
            ((position.y - self.origin.y) / self.zoom).floor() as i64,
        )
    }

    /// Where a pixel lands on the image: anywhere while wrapping, otherwise
    /// only inside it
    pub fn place(&self, (x, y): (i64, i64)) -> Option<(usize, usize)> {
        let (width, height) = (self.width as i64, self.height as i64);
        match self.wrap {
            true => Some((x.rem_euclid(width) as usize, y.rem_euclid(height) as usize)),
            false if x >= 0 && y >= 0 && x < width && y < height => Some((x as usize, y as usize)),
            false => None,
        }
    }

    pub fn get_screen_rect(&self, (x, y): (i64, i64)) -> Rect {
        Rect::from_min_size(
            self.origin + Vec2::new(x as f32 * self.zoom, y as f32 * self.zoom),
            Vec2::splat(self.zoom),
        )
    }

    pub fn is_wrapping(&self) -> bool {
        self.wrap
    }
}

/// Shows `textures`, bottom to top, of a `width`×`height` image. `paints`
/// keeps the primary button for `add`, which draws over the image and
/// handles input; otherwise dragging pans while wrapping. Returns the
/// hovered pixel
pub fn show_view(
    ui: &mut egui::Ui,
    state: &mut ViewState,
    width: usize,
    height: usize,
    textures: &[&TextureHandle],
    paints: bool,
    add: impl FnOnce(&mut egui::Ui, &Frame, &Response, &egui::Painter),
) -> Option<(usize, usize)> {
    let available = ui.available_size();
    if state.fit_requested {
        let fit = (available.x / width as f32).min(available.y / height as f32).floor();
        state.zoom = (fit as usize).clamp(1, MAX_ZOOM);
        let tile = Vec2::new(width as f32, height as f32) * state.zoom as f32;
        // The middle copy sits in the middle of the view
        state.pan = (available - tile) / 2f32;
        state.fit_requested = false;
    }
    let zoom = state.zoom as f32;
    let tile = Vec2::new(width as f32 * zoom, height as f32 * zoom);
    let sense = Sense::click_and_drag();
    let wrap = state.wrap;
    let mut hovered = None;
    let mut zoom_step = 0;
    let show = |ui: &mut egui::Ui, rect: Rect, response: Response, origin: Pos2| {
        let painter = ui.painter_at(rect);
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1f32, 1f32));
        // Copies covering the visible part
        let visible = rect.intersect(ui.clip_rect());
        let (columns, rows) = match wrap {
            true => (
                ((visible.min.x - origin.x) / tile.x).floor() as i64..((visible.max.x - origin.x) / tile.x).ceil() as i64,
                ((visible.min.y - origin.y) / tile.y).floor() as i64..((visible.max.y - origin.y) / tile.y).ceil() as i64,
            ),
            false => (0..1, 0..1),
        };
        for row in rows.clone() {
            for column in columns.clone() {
                let copy = Rect::from_min_size(origin + Vec2::new(column as f32 * tile.x, row as f32 * tile.y), tile);
                crate::document::paint_checkerboard(&painter, copy);
                for texture in textures {
                    painter.image(texture.id(), copy, uv, Color32::WHITE);
                }
            }
        }
        // Only the original copy is outlined, so seams stay visible; drawn
        // last so its neighbours do not cover it
        if wrap {
            let original = Rect::from_min_size(origin, tile);
            painter.rect_stroke(original, 0f32, Stroke::new(1f32, Color32::from_white_alpha(60)), StrokeKind::Outside);
        }
        let frame = Frame {
            origin,
            zoom,
            width,
            height,
            wrap,
        };
        if let Some(pointer) = response.hover_pos() {
            let pixel = frame.get_pixel(pointer);
            hovered = frame.place(pixel);
            if hovered.is_some() && (paints || zoom >= 4f32) {
                painter.rect_stroke(frame.get_screen_rect(pixel), 0f32, Stroke::new(1f32, Color32::WHITE), StrokeKind::Inside);
            }
            // Ctrl + scroll zooms
            zoom_step = match ui.input(|input| input.zoom_delta()) {
                delta if delta > 1f32 => 1,
                delta if delta < 1f32 => -1,
                _ => 0,
            };
        }
        add(ui, &frame, &response, &painter);
        response
    };
    match wrap {
        true => {
            let (rect, response) = ui.allocate_exact_size(available, sense);
            // Scrolling and the middle button pan; so does the primary
            // button when it does not paint
            let mut pan = Vec2::ZERO;
            if response.hovered() {
                let (scroll, zooming) = ui.input(|input| (input.smooth_scroll_delta, input.modifiers.command));
                if !zooming {
                    pan += scroll;
                }
            }
            if response.dragged_by(PointerButton::Middle) || (!paints && response.dragged_by(PointerButton::Primary)) {
                pan += response.drag_delta();
            }
            state.pan += pan;
            show(ui, rect, response, rect.min + state.pan);
        }
        false => {
            egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
                let (rect, response) = ui.allocate_exact_size(tile, sense);
                show(ui, rect, response, rect.min);
            });
        }
    }
    state.zoom = state.zoom.saturating_add_signed(zoom_step).clamp(1, MAX_ZOOM);
    hovered
}
