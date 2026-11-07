use image::DynamicImage;
use std::path::PathBuf;

use super::Palette;
use crate::indexed_image::IndexedImage;

impl Palette {
    pub fn save_image(&self, image: &IndexedImage, path: PathBuf) {
        let mut result_img = DynamicImage::new(
            *image.get_width() as u32,
            *image.get_height() as u32,
            image::ColorType::Rgba32F,
        )
        .into_rgba32f();
        for x in 0..*image.get_width() {
            for y in 0..*image.get_height() {
                result_img.put_pixel(
                    x as u32,
                    y as u32,
                    self.get_color_of_index(&image.colors[x + y * image.get_width()])
                        .unwrap()
                        .set_alpha(&image.alpha.get(x + y * image.get_width()).unwrap())
                        .into(),
                );
            }
        }

        DynamicImage::from(result_img)
            .into_rgba8()
            .save(path)
            .unwrap()
    }

    pub fn save_self(&self, path: PathBuf) {
        let image = self.create_own_indexed_image();
        self.save_image(&image, path);
    }
}
