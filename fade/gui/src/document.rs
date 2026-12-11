//! What is edited: the fade settings with the files they name, and the
//! palette those files give

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use eframe::egui::Color32;
use indexmap::IndexMap;
use pal_fade::settings::{FadeSettings, RangeFade};
use palettecore::LoadedImage;
use palettecore::color::ConvertibleColor;
use palettecore::color_palette::{Palette, PaletteIndex, RangeId};
use palettecore_widgets::{Swatch, get_relative};

/// The settings as edited and undone, with absolute paths
#[derive(Clone, PartialEq, Default, Debug)]
pub struct Document {
    pub palette: Option<PathBuf>,
    pub definitions: Option<PathBuf>,
    pub output: Option<PathBuf>,
    pub fog_output: Option<PathBuf>,
    pub default: RangeFade,
    pub ranges: IndexMap<String, RangeFade>,
}

impl Document {
    /// Settings read from a file in `directory`
    pub fn create_from_settings(settings: FadeSettings, directory: &Path) -> Self {
        let join = |path: Option<String>| path.map(|path| normalise(&directory.join(path)));
        Document {
            palette: join(settings.palette),
            definitions: join(settings.definitions),
            output: join(settings.output),
            fog_output: join(settings.fog_output),
            default: settings.default,
            ranges: settings.ranges,
        }
    }

    /// Settings to save in a file in `directory`
    pub fn create_settings(&self, directory: &Path) -> FadeSettings {
        let relative = |path: &Option<PathBuf>| path.as_deref().map(|path| get_relative(path, directory));
        FadeSettings {
            palette: relative(&self.palette),
            definitions: relative(&self.definitions),
            output: relative(&self.output),
            fog_output: relative(&self.fog_output),
            default: self.default.clone(),
            ranges: self.ranges.clone(),
        }
    }

    /// The settings of `range`, or of the defaults when None
    pub fn get_fade(&self, range: Option<&str>) -> RangeFade {
        match range {
            None => self.default.clone(),
            Some(name) => self.ranges.get(name).cloned().unwrap_or_default(),
        }
    }

    /// Replaces the settings of `range`, or the defaults when None. A
    /// range that sets nothing leaves the file; one that starts setting
    /// something takes its place among `names`, the ranges in order
    pub fn set_fade(&mut self, range: Option<&str>, fade: RangeFade, names: &[String]) {
        let Some(name) = range else {
            self.default = fade;
            return;
        };
        if fade.is_empty() {
            self.ranges.shift_remove(name);
            return;
        }
        let added = !self.ranges.contains_key(name);
        self.ranges.insert(name.to_string(), fade);
        if added {
            let position = |name: &String| names.iter().position(|other| other == name).unwrap_or(usize::MAX);
            self.ranges.sort_by(|a, _, b, _| position(a).cmp(&position(b)));
        }
    }
}

/// `path` without `.` and with each `..` taking away the folder before it
fn normalise(path: &Path) -> PathBuf {
    let mut parts: Vec<Component> = vec![];
    for component in path.components() {
        match component {
            Component::CurDir => (),
            Component::ParentDir if matches!(parts.last(), Some(Component::Normal(_))) => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts.iter().collect()
}

/// A palette with its ranges, as the views need it
pub struct Loaded {
    pub palette: Palette,
    /// The palette's colors as loaded, to match texture colors to
    pub source: Vec<ConvertibleColor>,
    pub colors: Vec<Color32>,
    pub lightness: Vec<f32>,
    /// Range names in the order of the definitions
    pub names: Vec<String>,
    /// Ranges in the order of the definitions, as `names`
    pub ids: Vec<RangeId>,
    /// The position in `names` of each index's range
    pub range_of: Vec<usize>,
    positions: HashMap<RangeId, usize>,
}

impl Loaded {
    pub fn load(palette: &Path, definitions: &Path) -> Result<Self, String> {
        let image = LoadedImage::load(palette).map_err(|error| error.to_string())?;
        let palette = Palette::new(image, definitions).map_err(|error| error.to_string())?;
        let range_set = palette.get_range_set();
        let ids: Vec<RangeId> = range_set.get_range_ids().collect();
        let positions: HashMap<RangeId, usize> = ids.iter().enumerate().map(|(position, id)| (*id, position)).collect();
        let names = ids.iter().map(|id| range_set.get_range_name(*id).to_string()).collect();
        let range_of = palette
            .create_own_indexed_image()
            .get_pixels()
            .iter()
            .map(|pixel| positions[&pixel.get_range()])
            .collect();
        let indices = (0..palette.len()).map(PaletteIndex::from);
        let source: Vec<ConvertibleColor> = indices.clone().map(|index| palette.get_color(index)).collect();
        let colors = indices.clone().map(|index| Swatch::create_rounded(&palette.get_color(index)).color).collect();
        let lightness = indices.map(|index| palette.get_lightness(index)).collect();
        Ok(Loaded {
            palette,
            source,
            colors,
            lightness,
            names,
            ids,
            range_of,
            positions,
        })
    }

    pub fn get_name(&self, range: RangeId) -> &str {
        &self.names[self.positions[&range]]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_normalised() {
        assert_eq!(normalise(Path::new("/a/b/../c/./d.png")), PathBuf::from("/a/c/d.png"));
        assert_eq!(normalise(Path::new("../x")), PathBuf::from("../x"));
    }

    #[test]
    fn ranges_that_set_nothing_leave_the_file() {
        let names: Vec<String> = ["A", "B", "C"].map(String::from).to_vec();
        let mut document = Document::default();
        let fade = RangeFade {
            invuln_range: Some("A".to_string()),
            ..Default::default()
        };
        document.set_fade(Some("C"), fade.clone(), &names);
        document.set_fade(Some("A"), fade.clone(), &names);
        assert_eq!(document.ranges.keys().collect::<Vec<_>>(), ["A", "C"]);
        document.set_fade(Some("A"), RangeFade::default(), &names);
        assert_eq!(document.ranges.keys().collect::<Vec<_>>(), ["C"]);
        document.set_fade(None, fade.clone(), &names);
        assert_eq!(document.default, fade);
    }

    #[test]
    fn saved_paths_are_relative_and_read_back() {
        let source = r#"(palette: "../palettes/p.png", definitions: "p.ranges", ranges: {"A": (falloff: Fullbright)})"#;
        let directory = Path::new("/projects/doom/fades");
        let document = Document::create_from_settings(FadeSettings::read(source).unwrap(), directory);
        assert_eq!(document.palette, Some(PathBuf::from("/projects/doom/palettes/p.png")));
        let settings = document.create_settings(directory);
        assert_eq!(settings.palette.as_deref(), Some("../palettes/p.png"));
        assert_eq!(settings.definitions.as_deref(), Some("p.ranges"));
        assert_eq!(Document::create_from_settings(settings, directory), document);
    }
}
