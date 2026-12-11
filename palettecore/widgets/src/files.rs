use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::watched::get_modified;

/// Extensions of the images a folder contributes
pub const IMAGE_EXTENSIONS: [&str; 6] = ["png", "bmp", "gif", "tga", "jpg", "jpeg"];

/// One image file read for previews
pub struct LoadedFile<T> {
    pub path: PathBuf,
    modified: Option<SystemTime>,
    pub image: Result<T, String>,
}

impl<T> LoadedFile<T> {
    /// The file name
    pub fn get_name(&self) -> String {
        self.path
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_default()
    }
}

/// A file or a folder chosen
struct Entry {
    path: PathBuf,
    /// When the folder's listing last changed; for files, unused
    modified: Option<SystemTime>,
}

/// Image files and folders of them, read with a function the caller
/// gives, and read again when they change on disk
pub struct PreviewFiles<T> {
    entries: Vec<Entry>,
    pub files: Vec<LoadedFile<T>>,
    /// Changes whenever the files do, so drawings of them can tell
    generation: u64,
}

impl<T> Default for PreviewFiles<T> {
    fn default() -> Self {
        PreviewFiles {
            entries: vec![],
            files: vec![],
            generation: 0,
        }
    }
}

/// Images of the folder, by name
fn list_folder(path: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(path)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| {
            path.is_file()
                && path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| IMAGE_EXTENSIONS.contains(&extension.to_lowercase().as_str()))
        })
        .collect();
    paths.sort();
    paths
}

impl<T> PreviewFiles<T> {
    /// The files and folders chosen, as given
    pub fn get_paths(&self) -> Vec<PathBuf> {
        self.entries.iter().map(|entry| entry.path.clone()).collect()
    }

    pub fn get_generation(&self) -> u64 {
        self.generation
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Adds files and folders, leaving out those already there
    pub fn add(&mut self, paths: Vec<PathBuf>, read: &impl Fn(&Path) -> Result<T, String>) {
        for path in paths {
            if self.entries.iter().all(|entry| entry.path != path) {
                self.entries.push(Entry { path, modified: None });
            }
        }
        self.reload(read);
    }

    pub fn remove(&mut self, path: &Path, read: &impl Fn(&Path) -> Result<T, String>) {
        self.entries.retain(|entry| entry.path != path);
        self.reload(read);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.files.clear();
        self.generation += 1;
    }

    /// Reads every file again, as when the palette they are read with
    /// changed
    pub fn reload(&mut self, read: &impl Fn(&Path) -> Result<T, String>) {
        let mut paths = vec![];
        for entry in &mut self.entries {
            entry.modified = get_modified(&entry.path);
            match entry.path.is_dir() {
                true => paths.extend(list_folder(&entry.path)),
                false => paths.push(entry.path.clone()),
            }
        }
        let mut seen = std::collections::HashSet::new();
        paths.retain(|path| seen.insert(path.clone()));
        self.files = paths
            .into_iter()
            .map(|path| LoadedFile {
                modified: get_modified(&path),
                image: read(&path),
                path,
            })
            .collect();
        self.generation += 1;
    }

    /// Reads again what changed on disk: folders whose listing changed,
    /// and files rewritten; true when anything was
    pub fn poll(&mut self, read: &impl Fn(&Path) -> Result<T, String>) -> bool {
        let listing_changed = self
            .entries
            .iter()
            .any(|entry| entry.path.is_dir() && get_modified(&entry.path) != entry.modified);
        if listing_changed {
            self.reload(read);
            return true;
        }
        let mut changed = false;
        for file in &mut self.files {
            let modified = get_modified(&file.path);
            if modified != file.modified {
                file.modified = modified;
                file.image = read(&file.path);
                changed = true;
            }
        }
        if changed {
            self.generation += 1;
        }
        changed
    }

    /// Add files, Add folder and Clear, then each file or folder chosen
    /// with a button to remove it, and the files that could not be read
    pub fn show_controls(&mut self, ui: &mut egui::Ui, read: &impl Fn(&Path) -> Result<T, String>) {
        ui.horizontal_wrapped(|ui| {
            if ui.button("Add files").on_hover_text("images; they reload when they change").clicked()
                && let Some(paths) = rfd::FileDialog::new().add_filter("image", &IMAGE_EXTENSIONS).pick_files()
            {
                self.add(paths, read);
            }
            if ui
                .button("Add folder")
                .on_hover_text("every image in the folder, including those added later")
                .clicked()
                && let Some(path) = rfd::FileDialog::new().pick_folder()
            {
                self.add(vec![path], read);
            }
            if ui.add_enabled(!self.is_empty(), egui::Button::new("Clear")).clicked() {
                self.clear();
            }
        });
        let mut removed = None;
        if !self.entries.is_empty() {
            egui::CollapsingHeader::new(format!("{} images", self.files.len()))
                .id_salt("preview files")
                .show(ui, |ui| {
                    // Long names scroll rather than widening the panel
                    egui::ScrollArea::both().max_height(120f32).auto_shrink([false, true]).show(ui, |ui| {
                        for entry in &self.entries {
                            ui.horizontal(|ui| {
                                if ui.small_button("✕").on_hover_text("remove").clicked() {
                                    removed = Some(entry.path.clone());
                                }
                                let name = entry
                                    .path
                                    .file_name()
                                    .map(|name| name.to_string_lossy().to_string())
                                    .unwrap_or_default();
                                match entry.path.is_dir() {
                                    true => ui.label(format!("{name}/")),
                                    false => ui.label(name),
                                }
                                .on_hover_text(entry.path.display().to_string());
                            });
                        }
                    });
                });
        }
        for file in &self.files {
            if let Err(problem) = &file.image {
                ui.colored_label(egui::Color32::from_rgb(230, 90, 90), problem);
            }
        }
        if let Some(path) = removed {
            self.remove(&path, read);
        }
    }
}
