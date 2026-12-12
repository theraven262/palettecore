use std::path::{Component, Path, PathBuf};

/// `path` as seen from `directory`, with forward slashes, so saved files
/// hold no absolute paths
pub fn get_relative(path: &Path, directory: &Path) -> String {
    let path: Vec<Component> = path.components().collect();
    let directory: Vec<Component> = directory.components().collect();
    let common = path.iter().zip(&directory).take_while(|(a, b)| a == b).count();
    if common == 0 {
        return path.iter().collect::<PathBuf>().to_string_lossy().replace('\\', "/");
    }
    let parts: Vec<String> = std::iter::repeat_n("..".to_string(), directory.len() - common)
        .chain(path[common..].iter().map(|part| part.as_os_str().to_string_lossy().to_string()))
        .collect();
    parts.join("/")
}

/// Asks where to save, starting beside `current`. Every format is a filter
/// of its own, `(name, extension)`, the one of `current`'s extension first:
/// some file dialogs (KDE's) give a typed name the first extension of the
/// filter chosen, so one filter of several extensions would turn every
/// name into the first.
pub fn choose_save_path(current: Option<&Path>, formats: &[(&str, &str)]) -> Option<PathBuf> {
    let current_extension = current.and_then(Path::extension).map(|extension| extension.to_string_lossy().to_lowercase());
    let mut ordered: Vec<&(&str, &str)> = formats.iter().collect();
    ordered.sort_by_key(|(_, extension)| Some(extension.to_lowercase()) != current_extension);
    let mut dialog = rfd::FileDialog::new();
    for (name, extension) in ordered {
        dialog = dialog.add_filter(*name, &[*extension]);
    }
    if let Some(path) = current {
        if let Some(file_name) = path.file_name() {
            dialog = dialog.set_file_name(file_name.to_string_lossy());
        }
        if let Some(directory) = path.parent() {
            dialog = dialog.set_directory(directory);
        }
    }
    dialog.save_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_paths_are_relative() {
        let directory = Path::new("/projects/doom/edits");
        assert_eq!(get_relative(Path::new("/projects/doom/edits/out.png"), directory), "out.png");
        assert_eq!(get_relative(Path::new("/projects/doom/luts/doom.png"), directory), "../luts/doom.png");
        assert_eq!(get_relative(Path::new("/projects/doom/edits/sub/a.ranges"), directory), "sub/a.ranges");
    }
}
