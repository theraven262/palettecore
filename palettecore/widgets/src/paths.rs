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
