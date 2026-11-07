use std::path::PathBuf;

use image::{ImageReader, Rgba32FImage};

pub struct LoadedImage {
    pub(crate) image: Rgba32FImage,
}

impl From<PathBuf> for LoadedImage {
    fn from(path: PathBuf) -> Self {
        LoadedImage {
            image: ImageReader::open(path)
                .unwrap()
                .decode()
                .unwrap()
                .into_rgba32f(),
        }
    }
}
