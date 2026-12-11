//! Textures in the source palette and as converted, side by side

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;

use palettecore::LoadedImage;
use palettecore_widgets::{ImageGroup, ImageLayer, ImageView, PreviewFiles};
use eframe::egui::{self, Color32};

use crate::model::{Focus, Model};

const UNMAPPED_COLOR: Color32 = Color32::from_rgb(255, 0, 255);
const FADED_COLOR: Color32 = Color32::from_gray(40);

/// A texture indexed in the source palette, as the CLI indexes it: each
/// pixel by the nearest source color
pub struct Texture {
    pub width: usize,
    pub height: usize,
    pub indices: Vec<usize>,
    pub alpha: Vec<u8>,
}

/// Reads a texture against the source palette
pub fn read_texture(path: &Path, model: &Model) -> Result<Texture, String> {
    let Some(source) = &model.source else {
        return Err(format!("{}: open the source palette to read it", path.display()));
    };
    let loaded = LoadedImage::load(path).map_err(|error| error.to_string())?;
    let image = source.palette.quantise_image(&loaded);
    Ok(Texture {
        width: image.get_width(),
        height: image.get_height(),
        indices: image.get_pixels().iter().map(|pixel| pixel.get_index().get_position()).collect(),
        alpha: image
            .get_pixels()
            .iter()
            .map(|pixel| (pixel.get_alpha().clamp(0f32, 1f32) * 255f32).round() as u8)
            .collect(),
    })
}

pub struct Preview {
    pub files: PreviewFiles<Texture>,
    view: ImageView,
    /// Generation and count of the files drawn last
    drawn: (u64, usize),
    /// Fade every pixel but those of the colors pointed at elsewhere
    pub follow_focus: bool,
}

impl Preview {
    pub fn new() -> Self {
        Preview {
            files: PreviewFiles::default(),
            view: ImageView::new("texture"),
            drawn: (u64::MAX, 0),
            follow_focus: true,
        }
    }

    /// Fits the view when files were added or removed, and forgets what
    /// was drawn whenever the files changed
    fn follow_files(&mut self) {
        let now = (self.files.get_generation(), self.files.files.len());
        if now != self.drawn {
            self.view.reset(now.1 != self.drawn.1);
            self.drawn = now;
        }
    }
}

fn get_key(colors: &[Color32], focused: &[usize], generation: u64, file: usize, layer: usize) -> u64 {
    let mut hasher = DefaultHasher::new();
    (colors, focused, generation, file, layer).hash(&mut hasher);
    hasher.finish()
}

fn create_pixels(texture: &Texture, colors: &[Color32], focused: &[usize]) -> Vec<Color32> {
    texture
        .indices
        .iter()
        .zip(&texture.alpha)
        .map(|(index, alpha)| {
            if *alpha == 0 {
                return Color32::TRANSPARENT;
            }
            let mut color = colors[*index];
            if !focused.is_empty() && !focused.contains(index) {
                color = color.lerp_to_gamma(FADED_COLOR, 0.85);
            }
            let [red, green, blue, _] = color.to_array();
            Color32::from_rgba_unmultiplied(red, green, blue, *alpha)
        })
        .collect()
}

/// The textures' controls and the textures; `focus` is what is pointed
/// at in another view. Returns the source color pointed at in a texture
pub fn show_preview(ui: &mut egui::Ui, preview: &mut Preview, model: &Model, focus: Option<Focus>) -> Option<Focus> {
    preview.files.show_controls(ui, &|path: &Path| read_texture(path, model));
    preview.follow_files();
    let (Some(source), Some(target), Some(mapped)) = (&model.source, &model.target, &model.mapped) else {
        ui.weak("Open both palettes to see textures converted.");
        return None;
    };
    let files: Vec<(String, &Texture)> = preview
        .files
        .files
        .iter()
        .filter_map(|file| Some((file.get_name(), file.image.as_ref().ok()?)))
        .collect();
    if files.is_empty() {
        ui.weak("Add textures in the source palette to see them converted.");
        return None;
    }
    ui.horizontal_wrapped(|ui| {
        preview.view.show_zoom_controls(ui);
        ui.checkbox(&mut preview.follow_focus, "Pointed color")
            .on_hover_text("while pointing at a color in the graph or palette, fade every other color");
        ui.weak("source, converted");
    });
    let focused = match preview.follow_focus {
        true => model.get_focused_sources(focus),
        false => vec![],
    };
    let source_colors: Vec<Color32> = source.swatches.iter().map(|swatch| swatch.color).collect();
    let result_colors: Vec<Color32> = mapped
        .targets
        .iter()
        .map(|mapped_index| mapped_index.map_or(UNMAPPED_COLOR, |index| target.swatches[index].color))
        .collect();
    let generation = preview.files.get_generation();
    type Create<'a> = Box<dyn Fn() -> Vec<Color32> + 'a>;
    let creators: Vec<[Create; 2]> = files
        .iter()
        .map(|(_, texture)| {
            let texture = *texture;
            let (source_colors, result_colors, focused) = (&source_colors, &result_colors, &focused);
            [
                Box::new(move || create_pixels(texture, source_colors, focused)) as Create,
                Box::new(move || create_pixels(texture, result_colors, focused)) as Create,
            ]
        })
        .collect();
    let groups: Vec<ImageGroup> = files
        .iter()
        .zip(&creators)
        .enumerate()
        .map(|(position, ((name, texture), creates))| ImageGroup {
            label: Some(format!("{name} · {}×{}", texture.width, texture.height)),
            layers: [&source_colors, &result_colors]
                .into_iter()
                .zip(creates)
                .enumerate()
                .map(|(number, (colors, create))| ImageLayer {
                    width: texture.width,
                    height: texture.height,
                    key: get_key(colors, &focused, generation, position, number),
                    create_pixels: create.as_ref(),
                })
                .collect(),
        })
        .collect();
    let shown = preview.view.show(ui, &groups);
    let hover = shown.hovered?;
    let (_, texture) = files.get(hover.group)?;
    let position = hover.y * texture.width + hover.x;
    (texture.alpha[position] > 0).then(|| Focus::Source(texture.indices[position]))
}
