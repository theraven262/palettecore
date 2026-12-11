//! Previews of the colormap: captures of a game scene rebuilt with the
//! colormap edited, and textures shown at one light row

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

use eframe::egui::{self, Color32};
use pal_fade::colormap::{Cell, FADE_ROWS, INVULN_ROW, ROWS};
use palettecore::palette_edit::{PreviewImage, read_preview_image};
use palettecore_widgets::{ImageGroup, ImageLayer, ImageView, PreviewFiles};

use crate::document::Loaded;

/// Pixels of a capture that do not decode
const UNDECODABLE_COLOR: Color32 = Color32::from_rgb(255, 0, 255);
/// Capture colors are on a grid of this step in red and green
const GRID_STEP: i32 = 17;
/// How far a capture color may lie from the grid and still decode
const TOLERANCE: i32 = 8;
const INDEX_SUFFIX: &str = "_index";
const LIGHT_SUFFIX: &str = "_light";

/// A scene captured twice: once showing each pixel's palette index, once
/// its colormap row, each encoded as red (value mod 16)·17 and green
/// (value div 16)·17
pub struct Capture {
    pub width: usize,
    pub height: usize,
    /// Palette index and colormap row of each pixel; None where either
    /// image does not decode
    pub pixels: Vec<Option<(usize, usize)>>,
    pub undecodable: usize,
}

/// A file of a capture pair: the index image, read with its light image,
/// or the light image, which is read with its partner
pub enum CaptureFile {
    Pair(Capture),
    Light,
}

/// The value a capture color encodes, if it lies close enough to the grid
fn decode([red, green, blue]: [u8; 3]) -> Option<usize> {
    let snap = |value: u8| {
        let step = (value as i32 + GRID_STEP / 2) / GRID_STEP;
        ((value as i32 - step * GRID_STEP).abs() <= TOLERANCE).then_some(step as usize)
    };
    match blue as i32 <= TOLERANCE {
        true => Some(snap(red)? + 16 * snap(green)?),
        false => None,
    }
}

fn read_rgb(path: &Path) -> Result<image::RgbImage, String> {
    image::open(path)
        .map(|image| image.into_rgb8())
        .map_err(|error| format!("{}: {error}", path.display()))
}

/// Reads a capture pair from its index image, named `…_index`, and the
/// light image beside it, named `…_light`
pub fn read_capture(path: &Path, palette_len: usize) -> Result<CaptureFile, String> {
    let stem = path.file_stem().map(|stem| stem.to_string_lossy().to_string()).unwrap_or_default();
    if stem.ends_with(LIGHT_SUFFIX) {
        return Ok(CaptureFile::Light);
    }
    let Some(base) = stem.strip_suffix(INDEX_SUFFIX) else {
        return Err(format!(
            "{}: a capture is a pair of images named …{INDEX_SUFFIX} and …{LIGHT_SUFFIX}",
            path.display()
        ));
    };
    let mut light_path = PathBuf::from(path);
    light_path.set_file_name(format!(
        "{base}{LIGHT_SUFFIX}.{}",
        path.extension().map(|extension| extension.to_string_lossy().to_string()).unwrap_or_default()
    ));
    let indices = read_rgb(path)?;
    let rows = read_rgb(&light_path)?;
    if indices.dimensions() != rows.dimensions() {
        return Err(format!(
            "{}: {}×{} while {} is {}×{}",
            path.display(),
            indices.width(),
            indices.height(),
            light_path.display(),
            rows.width(),
            rows.height()
        ));
    }
    let pixels: Vec<Option<(usize, usize)>> = indices
        .pixels()
        .zip(rows.pixels())
        .map(|(index, row)| {
            let index = decode(index.0).filter(|index| *index < palette_len)?;
            let row = decode(row.0).filter(|row| *row < ROWS)?;
            Some((index, row))
        })
        .collect();
    Ok(CaptureFile::Pair(Capture {
        width: indices.width() as usize,
        height: indices.height() as usize,
        undecodable: pixels.iter().filter(|pixel| pixel.is_none()).count(),
        pixels,
    }))
}

/// Which previews are shown; each has its own zoom
#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Captures,
    Textures,
}

pub struct Preview {
    pub captures: PreviewFiles<CaptureFile>,
    pub textures: PreviewFiles<PreviewImage>,
    pub tab: Tab,
    /// The colormap row textures are shown at
    pub row: usize,
    capture_view: ImageView,
    texture_view: ImageView,
    /// Generation and count of the files drawn last, by tab
    drawn: [(u64, usize); 2],
}

/// What the preview hands back: the palette index and row under the
/// pointer
#[derive(Default)]
pub struct PreviewResponse {
    pub hovered: Option<(usize, usize)>,
}

impl Preview {
    pub fn new() -> Self {
        Preview {
            captures: PreviewFiles::default(),
            textures: PreviewFiles::default(),
            tab: Tab::Captures,
            row: 0,
            capture_view: ImageView::new("capture"),
            texture_view: ImageView::new("texture"),
            drawn: [(u64::MAX, 0); 2],
        }
    }

    /// Reads every file again with another palette
    pub fn reload(&mut self, loaded: Option<&Loaded>) {
        let (captures, textures) = get_readers(loaded);
        self.captures.reload(&captures);
        self.textures.reload(&textures);
    }

    /// Reads again what changed on disk
    pub fn poll(&mut self, loaded: Option<&Loaded>) {
        let (captures, textures) = get_readers(loaded);
        self.captures.poll(&captures);
        self.textures.poll(&textures);
    }

    pub fn add(&mut self, captures: Vec<PathBuf>, textures: Vec<PathBuf>, loaded: Option<&Loaded>) {
        let (read_capture, read_texture) = get_readers(loaded);
        self.captures.add(captures, &read_capture);
        self.textures.add(textures, &read_texture);
        if self.captures.is_empty() && !self.textures.is_empty() {
            self.tab = Tab::Textures;
        }
    }

    /// Fits the view when files were added or removed, and forgets what
    /// was drawn whenever the files changed
    fn follow_files(&mut self) {
        let now = [
            (self.captures.get_generation(), self.captures.files.len()),
            (self.textures.get_generation(), self.textures.files.len()),
        ];
        for (view, (now, drawn)) in [&mut self.capture_view, &mut self.texture_view]
            .into_iter()
            .zip(now.iter().zip(&mut self.drawn))
        {
            if now != drawn {
                view.reset(now.1 != drawn.1);
                *drawn = *now;
            }
        }
    }
}

type Reader<T> = Box<dyn Fn(&Path) -> Result<T, String>>;

/// How captures and textures are read with the palette loaded
fn get_readers(loaded: Option<&Loaded>) -> (Reader<CaptureFile>, Reader<PreviewImage>) {
    let palette_len = loaded.map_or(0, |loaded| loaded.colors.len());
    let source = loaded.map(|loaded| loaded.source.clone()).unwrap_or_default();
    (
        Box::new(move |path: &Path| read_capture(path, palette_len)),
        Box::new(move |path: &Path| read_preview_image(path, &source).map_err(|error| error.to_string())),
    )
}

fn get_key(generation: u64, files: u64, file: usize, row: usize) -> u64 {
    let mut hasher = DefaultHasher::new();
    (generation, files, file, row).hash(&mut hasher);
    hasher.finish()
}

/// The name of a light row
pub fn describe_row(row: usize) -> String {
    match row {
        0..FADE_ROWS => format!("row {row}"),
        INVULN_ROW => format!("row {row}, invulnerability"),
        _ => format!("row {row}, index 0"),
    }
}

/// The controls and the previews; `generation` changes whenever `cells`
/// do
pub fn show_preview(
    ui: &mut egui::Ui,
    preview: &mut Preview,
    loaded: &Loaded,
    cells: &[Cell],
    generation: u64,
) -> PreviewResponse {
    let mut result = PreviewResponse::default();
    let (read_capture, read_texture) = get_readers(Some(loaded));
    ui.horizontal(|ui| {
        ui.selectable_value(&mut preview.tab, Tab::Captures, "Captures")
            .on_hover_text("a scene rebuilt from pairs of screenshots named …_index and …_light, taken with the capture WADs");
        ui.selectable_value(&mut preview.tab, Tab::Textures, "Textures")
            .on_hover_text("textures in the palette, shown at one light row");
    });
    preview.follow_files();
    let len = loaded.colors.len();
    let get_color = |index: usize, row: usize| loaded.colors[cells[row * len + index].index.get_position()];
    match preview.tab {
        Tab::Captures => {
            ui.push_id("captures", |ui| preview.captures.show_controls(ui, &read_capture));
            ui.horizontal(|ui| preview.capture_view.show_zoom_controls(ui));
            ui.separator();
            let captures: Vec<(String, &Capture)> = preview
                .captures
                .files
                .iter()
                .filter_map(|file| match &file.image {
                    Ok(CaptureFile::Pair(capture)) => Some((file.get_name(), capture)),
                    _ => None,
                })
                .collect();
            if captures.is_empty() {
                ui.weak("Add captures: pairs of screenshots named …_index and …_light, taken with the capture WADs.");
                return result;
            }
            if cells.is_empty() {
                return result;
            }
            let create_pixels: Vec<Box<dyn Fn() -> Vec<Color32> + '_>> = captures
                .iter()
                .map(|(_, capture)| {
                    Box::new(move || {
                        capture
                            .pixels
                            .iter()
                            .map(|pixel| pixel.map_or(UNDECODABLE_COLOR, |(index, row)| get_color(index, row)))
                            .collect()
                    }) as Box<dyn Fn() -> Vec<Color32> + '_>
                })
                .collect();
            let groups: Vec<ImageGroup> = captures
                .iter()
                .zip(&create_pixels)
                .enumerate()
                .map(|(position, ((name, capture), create_pixels))| {
                    let mut label = format!("{name} · {}×{}", capture.width, capture.height);
                    if capture.undecodable > 0 {
                        label += &format!(" · {} undecodable", capture.undecodable);
                    }
                    ImageGroup {
                        label: Some(label),
                        layers: vec![ImageLayer {
                            width: capture.width,
                            height: capture.height,
                            key: get_key(generation, preview.captures.get_generation(), position, 0),
                            create_pixels: create_pixels.as_ref(),
                        }],
                    }
                })
                .collect();
            if let Some(hover) = preview.capture_view.show(ui, &groups).hovered {
                let capture = captures[hover.group].1;
                result.hovered = capture.pixels[hover.y * capture.width + hover.x];
            }
        }
        Tab::Textures => {
            ui.push_id("textures", |ui| preview.textures.show_controls(ui, &read_texture));
            ui.horizontal(|ui| {
                ui.label("Light row");
                ui.add(egui::Slider::new(&mut preview.row, 0..=ROWS - 1))
                    .on_hover_text("the colormap row the textures are shown at");
                ui.weak(describe_row(preview.row));
            });
            ui.horizontal(|ui| preview.texture_view.show_zoom_controls(ui));
            ui.separator();
            let textures: Vec<(String, &PreviewImage)> = preview
                .textures
                .files
                .iter()
                .filter_map(|file| Some((file.get_name(), file.image.as_ref().ok()?)))
                .collect();
            if textures.is_empty() {
                ui.weak("Add textures in the palette to see them at a light row.");
                return result;
            }
            if cells.is_empty() {
                return result;
            }
            let row = preview.row;
            let create_pixels: Vec<Box<dyn Fn() -> Vec<Color32> + '_>> = textures
                .iter()
                .map(|(_, texture)| {
                    Box::new(move || {
                        texture
                            .indices
                            .iter()
                            .map(|index| index.map_or(Color32::TRANSPARENT, |index| get_color(index, row)))
                            .collect()
                    }) as Box<dyn Fn() -> Vec<Color32> + '_>
                })
                .collect();
            let groups: Vec<ImageGroup> = textures
                .iter()
                .zip(&create_pixels)
                .enumerate()
                .map(|(position, ((name, texture), create_pixels))| {
                    let mut label = format!("{name} · {}×{}", texture.width, texture.height);
                    let unmatched = texture.get_unmatched_count();
                    if unmatched > 0 {
                        label += &format!(" · {unmatched} unmatched");
                    }
                    ImageGroup {
                        label: Some(label),
                        layers: vec![ImageLayer {
                            width: texture.width,
                            height: texture.height,
                            key: get_key(generation, preview.textures.get_generation(), position, row),
                            create_pixels: create_pixels.as_ref(),
                        }],
                    }
                })
                .collect();
            if let Some(hover) = preview.texture_view.show(ui, &groups).hovered {
                let texture = textures[hover.group].1;
                result.hovered = texture.indices[hover.y * texture.width + hover.x].map(|index| (index, row));
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capture_colors_decode_with_some_distortion() {
        assert_eq!(decode([0, 0, 0]), Some(0));
        assert_eq!(decode([255, 255, 0]), Some(255));
        assert_eq!(decode([5 * 17 + 1, 3 * 17 - 1, 1]), Some(5 + 16 * 3));
        assert_eq!(decode([5 * 17 + 8, 0, 0]), Some(5));
        assert_eq!(decode([5 * 17 + 9, 0, 0]), Some(6));
        assert_eq!(decode([0, 0, 40]), None);
        // Every value survives the distortion seen from dsda-doom
        for value in 0..256usize {
            let red = ((value % 16) * 17) as u8;
            let green = ((value / 16) * 17) as u8;
            assert_eq!(decode([red.saturating_add(1), green.saturating_add(1), 1]), Some(value));
        }
    }

    #[test]
    fn captures_pair_their_index_and_light_images() {
        let directory = std::env::temp_dir().join(format!("pal-fade-gui-capture-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let encode = |value: usize| image::Rgb([((value % 16) * 17) as u8, ((value / 16) * 17) as u8, 0]);
        let indices = image::RgbImage::from_fn(3, 1, |x, _| match x {
            2 => image::Rgb([0, 0, 200]),
            _ => encode(40 + x as usize),
        });
        let rows = image::RgbImage::from_fn(3, 1, |x, _| encode(x as usize * 10));
        indices.save(directory.join("scene_index.png")).unwrap();
        rows.save(directory.join("scene_light.png")).unwrap();
        let read = read_capture(&directory.join("scene_index.png"), 256);
        let light = read_capture(&directory.join("scene_light.png"), 256);
        let unnamed = read_capture(&directory.join("scene.png"), 256);
        std::fs::remove_dir_all(&directory).unwrap();
        let Ok(CaptureFile::Pair(capture)) = read else {
            panic!("the pair was not read");
        };
        assert_eq!(capture.pixels, [Some((40, 0)), Some((41, 10)), None]);
        assert_eq!(capture.undecodable, 1);
        assert!(matches!(light, Ok(CaptureFile::Light)));
        assert!(unnamed.is_err());
    }
}
