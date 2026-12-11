use egui::{
    Align2, Color32, ColorImage, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, TextureFilter, TextureHandle,
    TextureOptions, Vec2,
};

const MIN_ZOOM: f32 = 1f32 / 16f32;
const MAX_ZOOM: f32 = 32f32;
/// Room between images and between groups
const GAP: f32 = 8f32;
/// Height of a group's label
const LABEL: f32 = 16f32;

/// One image, drawn from pixels made only when `key` changes, and only
/// while it is in view
pub struct ImageLayer<'a> {
    pub width: usize,
    pub height: usize,
    /// Differs whenever the pixels would
    pub key: u64,
    /// Row by row, `width × height` of them
    pub create_pixels: &'a dyn Fn() -> Vec<Color32>,
}

/// Images shown side by side, such as one texture before and after
pub struct ImageGroup<'a> {
    /// Drawn above the images
    pub label: Option<String>,
    pub layers: Vec<ImageLayer<'a>>,
}

/// A pixel under the pointer: the group and image it is in, and where
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ImageHover {
    pub group: usize,
    pub layer: usize,
    pub x: usize,
    pub y: usize,
}

#[derive(Default)]
pub struct ImageViewResponse {
    pub hovered: Option<ImageHover>,
    /// The hovered pixel was clicked
    pub clicked: bool,
}

/// Where a group goes, from the top left of the view
struct Placed {
    label: Option<Rect>,
    layers: Vec<Rect>,
}

/// Groups of images at one zoom, over a checkerboard where they are
/// transparent. A single group goes side by side or one above the other,
/// whichever fits better; several flow in rows
pub struct ImageView {
    name: String,
    zoom: f32,
    fit_requested: bool,
    /// Drawn textures by group and image
    textures: Vec<Vec<Option<(TextureHandle, u64)>>>,
}

impl ImageView {
    /// `name` tells the textures of different views apart
    pub fn new(name: &str) -> Self {
        ImageView {
            name: name.to_string(),
            zoom: 1f32,
            fit_requested: true,
            textures: vec![],
        }
    }

    /// Takes new images: forgets the textures drawn, and fits the view to
    /// them when `fit`
    pub fn reset(&mut self, fit: bool) {
        self.fit_requested |= fit;
        self.textures.clear();
    }

    pub fn request_fit(&mut self) {
        self.fit_requested = true;
    }

    pub fn change_zoom(&mut self, larger: bool) {
        self.zoom = match (larger, self.zoom >= 1f32) {
            (true, true) => self.zoom.floor() + 1f32,
            (true, false) => self.zoom * 2f32,
            (false, true) if self.zoom > 1f32 => self.zoom.ceil() - 1f32,
            (false, _) => self.zoom / 2f32,
        }
        .clamp(MIN_ZOOM, MAX_ZOOM);
    }

    /// −, the zoom, + and Fit, in the current line
    pub fn show_zoom_controls(&mut self, ui: &mut egui::Ui) {
        if ui.button("−").clicked() {
            self.change_zoom(false);
        }
        ui.label(match self.zoom >= 1f32 {
            true => format!("{}×", self.zoom),
            false => format!("1/{}", (1f32 / self.zoom).round()),
        });
        if ui.button("+").clicked() {
            self.change_zoom(true);
        }
        if ui.button("Fit").clicked() {
            self.fit_requested = true;
        }
    }

    fn update_texture(&mut self, ctx: &egui::Context, group: usize, position: usize, layer: &ImageLayer) {
        if self.textures.len() <= group {
            self.textures.resize_with(group + 1, Vec::new);
        }
        let textures = &mut self.textures[group];
        if textures.len() <= position {
            textures.resize_with(position + 1, || None);
        }
        if textures[position].as_ref().is_some_and(|(_, key)| *key == layer.key) {
            return;
        }
        let image = ColorImage::new([layer.width, layer.height], (layer.create_pixels)());
        let options = TextureOptions {
            minification: TextureFilter::Linear,
            ..TextureOptions::NEAREST
        };
        let texture = ctx.load_texture(format!("{} {group} {position}", self.name), image, options);
        textures[position] = Some((texture, layer.key));
    }

    /// Draws the groups in the rest of `ui`
    pub fn show(&mut self, ui: &mut egui::Ui, groups: &[ImageGroup]) -> ImageViewResponse {
        let mut result = ImageViewResponse::default();
        let groups: Vec<&ImageGroup> = groups.iter().filter(|group| !group.layers.is_empty()).collect();
        if groups.is_empty() {
            return result;
        }
        let available = ui.available_size();
        let single = groups.len() == 1;
        // A single group one above the other when that fits better
        let vertical = single && {
            let get_size = |vertical: bool| get_group_size(groups[0], 1f32, vertical);
            get_fit(get_size(true), available) > get_fit(get_size(false), available)
        };
        if self.fit_requested && available.x > 0f32 && available.y > 0f32 {
            let fit = match single {
                true => get_fit(get_group_size(groups[0], 1f32, vertical), available),
                // Several: the widest group fits across
                false => groups
                    .iter()
                    .map(|group| (available.x - GAP * (group.layers.len() as f32 - 1f32)) / get_group_size(group, 1f32, false).x)
                    .fold(f32::INFINITY, f32::min),
            };
            self.zoom = match fit >= 1f32 {
                true => fit.floor(),
                false => 2f32.powf(fit.log2().floor()),
            }
            .clamp(MIN_ZOOM, MAX_ZOOM);
            self.fit_requested = false;
        }
        let zoom = self.zoom;
        let (placed, total) = place_groups(&groups, zoom, vertical, available.x);
        let mut zoom_step = None;
        egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
            let (area, response) = ui.allocate_exact_size(total, Sense::click());
            let painter = ui.painter_at(area);
            let visible = painter.clip_rect();
            let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1f32, 1f32));
            let pointer = response.hover_pos();
            for (group_position, (group, place)) in groups.iter().zip(&placed).enumerate() {
                if let (Some(label), Some(text)) = (place.label, &group.label) {
                    // Cut off at the group's width, before the next group
                    let label = label.translate(area.min.to_vec2());
                    painter.with_clip_rect(label.intersect(visible)).text(
                        label.left_center(),
                        Align2::LEFT_CENTER,
                        text,
                        FontId::proportional(11f32),
                        ui.visuals().weak_text_color(),
                    );
                }
                let mut hovered = None;
                for (position, (layer, rect)) in group.layers.iter().zip(&place.layers).enumerate() {
                    let rect = rect.translate(area.min.to_vec2());
                    if !visible.intersects(rect) {
                        continue;
                    }
                    self.update_texture(ui.ctx(), group_position, position, layer);
                    paint_checkerboard(&painter, rect);
                    if let Some(Some((texture, _))) = self.textures[group_position].get(position) {
                        painter.image(texture.id(), rect, uv, Color32::WHITE);
                    }
                    if let Some(pointer) = pointer.filter(|pointer| rect.contains(*pointer)) {
                        let offset = (pointer - rect.min) / zoom;
                        let (x, y) = (offset.x as usize, offset.y as usize);
                        if x < layer.width && y < layer.height {
                            hovered = Some(ImageHover {
                                group: group_position,
                                layer: position,
                                x,
                                y,
                            });
                        }
                    }
                }
                let Some(hover) = hovered else {
                    continue;
                };
                // The same pixel outlined in every image of the group
                if zoom >= 4f32 {
                    for (layer, rect) in group.layers.iter().zip(&place.layers) {
                        if hover.x < layer.width && hover.y < layer.height {
                            let pixel = Rect::from_min_size(
                                rect.min + area.min.to_vec2() + Vec2::new(hover.x as f32, hover.y as f32) * zoom,
                                Vec2::splat(zoom),
                            );
                            painter.rect_stroke(pixel, 0f32, Stroke::new(1f32, Color32::WHITE), StrokeKind::Inside);
                        }
                    }
                }
                result.hovered = Some(hover);
                result.clicked = response.clicked();
            }
            // Ctrl + scroll zooms
            if pointer.is_some() {
                let delta = ui.input(|input| input.zoom_delta());
                if delta != 1f32 {
                    zoom_step = Some(delta > 1f32);
                }
            }
        });
        if let Some(larger) = zoom_step {
            self.change_zoom(larger);
        }
        result
    }
}

/// Size of a group's images at `zoom` with the gaps between, without its
/// label
fn get_group_size(group: &ImageGroup, zoom: f32, vertical: bool) -> Vec2 {
    let sizes = group.layers.iter().map(|layer| Vec2::new(layer.width as f32, layer.height as f32) * zoom);
    let gaps = GAP * (group.layers.len() as f32 - 1f32);
    match vertical {
        true => sizes.fold(Vec2::new(0f32, gaps), |total, size| Vec2::new(total.x.max(size.x), total.y + size.y)),
        false => sizes.fold(Vec2::new(gaps, 0f32), |total, size| Vec2::new(total.x + size.x, total.y.max(size.y))),
    }
}

/// The zoom at which something of `size` at 1× fills `available`
fn get_fit(size: Vec2, available: Vec2) -> f32 {
    (available.x / size.x).min(available.y / size.y)
}

/// Where each group goes, and the size of them all: rows of groups as
/// wide as `width` allows, at least one a row
fn place_groups(groups: &[&ImageGroup], zoom: f32, vertical: bool, width: f32) -> (Vec<Placed>, Vec2) {
    let mut placed = vec![];
    let (mut x, mut y, mut row_height, mut widest) = (0f32, 0f32, 0f32, 0f32);
    for group in groups {
        let label = match group.label {
            Some(_) => LABEL,
            None => 0f32,
        };
        let size = get_group_size(group, zoom, vertical);
        if x > 0f32 && x + size.x > width {
            x = 0f32;
            y += row_height + GAP;
            row_height = 0f32;
        }
        let top = y + label;
        let mut offset = 0f32;
        let layers = group
            .layers
            .iter()
            .map(|layer| {
                let layer_size = Vec2::new(layer.width as f32, layer.height as f32) * zoom;
                let min = match vertical {
                    true => Pos2::new(x, top + offset),
                    false => Pos2::new(x + offset, top),
                };
                offset += match vertical {
                    true => layer_size.y,
                    false => layer_size.x,
                } + GAP;
                Rect::from_min_size(min, layer_size)
            })
            .collect();
        placed.push(Placed {
            label: group.label.as_ref().map(|_| Rect::from_min_size(Pos2::new(x, y), Vec2::new(size.x.max(1f32), LABEL))),
            layers,
        });
        x += size.x + GAP * 2f32;
        widest = widest.max(x - GAP * 2f32);
        row_height = row_height.max(size.y + label);
    }
    (placed, Vec2::new(widest, y + row_height))
}

/// Squares behind transparent pixels
fn paint_checkerboard(painter: &egui::Painter, rect: Rect) {
    const SIZE: f32 = 8f32;
    painter.rect_filled(rect, 0f32, Color32::from_gray(90));
    let visible = rect.intersect(painter.clip_rect());
    if visible.is_negative() {
        return;
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn create_group(sizes: &[(usize, usize)], label: bool) -> ImageGroup<'static> {
        ImageGroup {
            label: label.then(|| "texture".to_string()),
            layers: sizes
                .iter()
                .map(|(width, height)| ImageLayer {
                    width: *width,
                    height: *height,
                    key: 0,
                    create_pixels: &Vec::new,
                })
                .collect(),
        }
    }

    #[test]
    fn groups_wrap_into_rows() {
        let wide = create_group(&[(64, 32), (64, 32)], true);
        let tall = create_group(&[(16, 64), (16, 64)], true);
        let groups = [&wide, &tall, &wide];
        // 136 + 16 + 40 fits in 200; the next group starts a row
        let (placed, total) = place_groups(&groups, 1f32, false, 200f32);
        assert_eq!(placed[0].layers[1].min, Pos2::new(72f32, LABEL));
        assert_eq!(placed[1].layers[0].min, Pos2::new(152f32, LABEL));
        assert_eq!(placed[2].layers[0].min, Pos2::new(0f32, LABEL + 64f32 + GAP + LABEL));
        assert_eq!(total, Vec2::new(192f32, (LABEL + 64f32) + GAP + (LABEL + 32f32)));
    }

    #[test]
    fn one_group_can_stand_one_above_the_other() {
        let group = create_group(&[(64, 16), (64, 16)], false);
        let (placed, total) = place_groups(&[&group], 2f32, true, 50f32);
        assert_eq!(placed[0].layers[1].min, Pos2::new(0f32, 32f32 + GAP));
        assert_eq!(total, Vec2::new(128f32, 64f32 + GAP));
    }
}
