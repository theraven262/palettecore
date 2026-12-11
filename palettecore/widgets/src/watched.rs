use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub fn get_modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|metadata| metadata.modified()).ok()
}

/// A file a window shows, watched for changes
#[derive(Default)]
pub struct Watched {
    pub path: Option<PathBuf>,
    pub modified: Option<SystemTime>,
    /// Why the file could not be read or written
    pub problem: Option<String>,
}

impl Watched {
    pub fn new(path: Option<PathBuf>) -> Self {
        Watched {
            path,
            ..Default::default()
        }
    }

    /// The file name, or "none"
    pub fn get_name(&self) -> String {
        self.path
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| "none".to_string())
    }

    /// Whether the file changed on disk since it was last read or written
    pub fn has_changed(&self) -> bool {
        self.path.as_deref().is_some_and(|path| get_modified(path) != self.modified)
    }

    /// Takes the file as read or written as it is now
    pub fn update_modified(&mut self) {
        self.modified = self.path.as_deref().and_then(get_modified);
    }
}
