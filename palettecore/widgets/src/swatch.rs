use palettecore::color::ConvertibleColor;
use egui::{Align2, Color32, FontId, Rect, Vec2};

/// One palette color as shown
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Swatch {
    pub color: Color32,
    pub lightness: f32,
}

impl Swatch {
    /// The color as saved, rounded to 8 bits, with the perceived
    /// lightness of the rounded color
    pub fn create_rounded(color: &ConvertibleColor) -> Self {
        let rgba = color.get_rgba8();
        Swatch {
            color: get_color32(rgba),
            lightness: ConvertibleColor::from_rgba8(rgba).get_perceived_lightness(),
        }
    }

    /// The color rounded for display, with the lightness of the exact color
    pub fn create_exact(color: &ConvertibleColor, lightness: f32) -> Self {
        Swatch {
            color: get_color32(color.get_rgba8()),
            lightness,
        }
    }

    /// Text over the color: dark on light colors, light on dark ones, faded
    pub fn get_text_color(&self) -> Color32 {
        match self.lightness > 60f32 {
            true => Color32::from_black_alpha(150),
            false => Color32::from_white_alpha(150),
        }
    }
}

fn get_color32([red, green, blue, alpha]: [u8; 4]) -> Color32 {
    Color32::from_rgba_unmultiplied(red, green, blue, alpha)
}

/// Which numbers are drawn over swatches
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Numbers {
    pub lightness: bool,
    pub indices: bool,
}

/// A color's lightness and index over it, as `numbers` asks; nothing on
/// cells too small to read
pub fn paint_numbers(painter: &egui::Painter, cell: Rect, index: usize, swatch: &Swatch, numbers: Numbers) {
    let size = cell.width().min(cell.height());
    if size < 14f32 {
        return;
    }
    let text_color = swatch.get_text_color();
    // Centred whether or not the index is shown: the index ends a quarter
    // of the way down, above the lightness, which starts a third of the way
    if numbers.lightness {
        painter.text(
            cell.center(),
            Align2::CENTER_CENTER,
            format!("{:.0}", swatch.lightness),
            FontId::proportional((size * 0.34).max(8f32)),
            text_color,
        );
    }
    if numbers.indices {
        painter.text(
            cell.left_top() + Vec2::splat(2f32),
            Align2::LEFT_TOP,
            index.to_string(),
            FontId::proportional((size * 0.24).max(7f32)),
            text_color,
        );
    }
}
