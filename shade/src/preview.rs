//! Textures or screenshots drawn with the colors shown, to judge edits on
//! real images

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;

use palettecore::color::ConvertibleColor;
use palettecore::palette_edit::{IndexSource, PreviewImage, read_preview_image};
use palettecore_widgets::{ImageGroup, ImageLayer, ImageView, PreviewFiles};
use eframe::egui::{self, Color32};

use crate::model::{Interaction, Model, Pick};

const UNMATCHED_COLOR: Color32 = Color32::from_rgb(255, 0, 255);
const FADED_COLOR: Color32 = Color32::from_gray(40);

/// What the drawn textures are made from
#[derive(Hash)]
struct Drawn {
    colors: Vec<Color32>,
    /// Range whose pixels alone are shown at full color
    range: Option<usize>,
    /// Index whose pixels alone are shown at full color
    index: Option<usize>,
    mark_unmatched: bool,
    /// Of the files
    generation: u64,
}

impl Drawn {
    fn get_key(&self, file: usize) -> u64 {
        let mut hasher = DefaultHasher::new();
        (self, file).hash(&mut hasher);
        hasher.finish()
    }
}

pub struct Preview {
    pub files: PreviewFiles<PreviewImage>,
    view: ImageView,
    /// Generation and count of the files drawn last
    drawn: (u64, usize),
    /// Fade the pixels of every range but the selected one
    pub only_selected: bool,
    /// Fade every pixel but those of the color hovered elsewhere
    pub follow_hovered: bool,
    pub mark_unmatched: bool,
}

/// Reads an image's indices against the source colors
pub fn read_image(path: &Path, source: &[ConvertibleColor]) -> Result<PreviewImage, String> {
    read_preview_image(path, source).map_err(|error| error.to_string())
}

impl Preview {
    pub fn new() -> Self {
        Preview {
            files: PreviewFiles::default(),
            view: ImageView::new("preview"),
            drawn: (u64::MAX, 0),
            only_selected: false,
            follow_hovered: true,
            mark_unmatched: true,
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

fn create_pixels(image: &PreviewImage, model: &Model, drawn: &Drawn) -> Vec<Color32> {
    let core = drawn.range.and_then(|range| model.definitions.get(range)).map(|range| &range.core);
    image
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
        .collect()
}

/// The images' controls and the images; `hovered_elsewhere` is the color
/// pointed at in another view
pub fn show_preview(
    ui: &mut egui::Ui,
    preview: &mut Preview,
    model: &Model,
    hovered_elsewhere: Option<usize>,
) -> Interaction {
    let mut interaction = Interaction::default();
    let read = |path: &Path| read_image(path, &model.source);
    preview.files.show_controls(ui, &read);
    preview.follow_files();
    let files: Vec<(String, &PreviewImage)> = preview
        .files
        .files
        .iter()
        .filter_map(|file| Some((file.get_name(), file.image.as_ref().ok()?)))
        .collect();
    if files.is_empty() {
        ui.weak("Add textures or screenshots to see the colors on them.");
        return interaction;
    }
    let unmatched: usize = files.iter().map(|(_, image)| image.get_unmatched_count()).sum();
    ui.horizontal_wrapped(|ui| {
        preview.view.show_zoom_controls(ui);
        ui.checkbox(&mut preview.only_selected, "Selected range")
            .on_hover_text("fade the pixels of every other range");
        ui.checkbox(&mut preview.follow_hovered, "Hovered color")
            .on_hover_text("while pointing at a color in the palette, strips or chart, fade every other color");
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
        generation: preview.files.get_generation(),
    };
    let creators: Vec<Box<dyn Fn() -> Vec<Color32> + '_>> = files
        .iter()
        .map(|(_, image)| {
            let (image, drawn) = (*image, &drawn);
            Box::new(move || create_pixels(image, model, drawn)) as Box<dyn Fn() -> Vec<Color32>>
        })
        .collect();
    let groups: Vec<ImageGroup> = files
        .iter()
        .zip(&creators)
        .enumerate()
        .map(|(position, ((name, image), create))| {
            let mut label = format!("{name} · {}×{}", image.width, image.height);
            if image.source == IndexSource::Matched {
                label += " · matched by color";
            }
            if image.get_unmatched_count() > 0 {
                label += &format!(" · {} unmatched", image.get_unmatched_count());
            }
            ImageGroup {
                label: Some(label),
                layers: vec![ImageLayer {
                    width: image.width,
                    height: image.height,
                    key: drawn.get_key(position),
                    create_pixels: create.as_ref(),
                }],
            }
        })
        .collect();
    let shown = preview.view.show(ui, &groups);
    if let Some(hover) = shown.hovered
        && let Some((_, image)) = files.get(hover.group)
        && let Some(index) = image.indices[hover.y * image.width + hover.x]
    {
        interaction.hovered = Some(index);
        if shown.clicked {
            interaction.clicked = Some(index);
            if let Some(range) = model.owners.get(index).and_then(|owners| owners.first()) {
                interaction.picked = Some(Pick::Select(*range));
            }
        }
    }
    interaction
}
