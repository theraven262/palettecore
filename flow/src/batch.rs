//! Running a pipeline once per file of a directory

use std::path::{Path, PathBuf};

/// Files directly in `directory`, sorted
pub fn list_files(directory: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(directory)
        .map_err(|error| format!("cannot read {}: {error}", directory.display()))?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_file())
        .collect();
    files.sort();
    Ok(files)
}

/// Every path written in a batch must depend on the batch parameter, or
/// runs would overwrite each other's results. Each item lists the templates
/// one path may come from: its own, or those of the text nodes giving it
pub fn check_batch_paths<'a>(param: &str, mut paths: impl Iterator<Item = Vec<&'a str>>) -> Result<(), String> {
    let (whole, stem) = (format!("{{{param}}}"), format!("{{{param}_stem}}"));
    match paths.any(|sources| !sources.iter().any(|path| path.contains(&whole) || path.contains(&stem))) {
        true => Err(format!(
            "in batch mode every output path must contain {whole} or {stem}, or be built from text that does"
        )),
        false => Ok(()),
    }
}
