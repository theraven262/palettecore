use egui::{Color32, DragValue, Rect, Sense, Stroke, Vec2};
use palettecore::color::{ConvertibleColor, OklchColor};

/// The most chroma the picker offers; sRGB reaches about 0.32
const MAX_CHROMA: f32 = 0.37;
const STRIP_SIZE: Vec2 = Vec2::new(220f32, 16f32);
/// Steps a strip is painted in
const STRIP_STEPS: usize = 48;

/// The color as shown, clipped into sRGB
pub fn get_oklch_color32(color: OklchColor) -> Color32 {
    let [red, green, blue, _] = ConvertibleColor::from(color).get_rgba8();
    Color32::from_rgb(red, green, blue)
}

/// An Oklch color picker: a swatch, then lightness, chroma and hue, each a
/// strip showing what changing it alone gives, to click or drag on, with a
/// number beside it; true when the color changed
pub fn edit_oklch(ui: &mut egui::Ui, color: &mut OklchColor) -> bool {
    let before = *color;
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(52f32), Sense::hover());
        ui.painter().rect_filled(rect, 3f32, get_oklch_color32(*color));
        ui.vertical(|ui| {
            let current = *color;
            edit_channel(ui, "L", &mut color.l, 0f32..=1f32, 0.002, |l| OklchColor { l, ..current });
            edit_channel(ui, "C", &mut color.c, 0f32..=MAX_CHROMA, 0.001, |c| OklchColor { c, ..current });
            edit_channel(ui, "H", &mut color.h, 0f32..=360f32, 0.5, |h| OklchColor { h, ..current });
        });
    });
    if !ConvertibleColor::from(*color).is_in_gamut() {
        ui.weak("outside sRGB: shown clipped");
    }
    *color != before
}

fn edit_channel(
    ui: &mut egui::Ui,
    label: &str,
    value: &mut f32,
    range: std::ops::RangeInclusive<f32>,
    speed: f64,
    create_color: impl Fn(f32) -> OklchColor,
) {
    let (low, high) = (*range.start(), *range.end());
    ui.horizontal(|ui| {
        ui.label(label);
        let (rect, response) = ui.allocate_exact_size(STRIP_SIZE, Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        let step = rect.width() / STRIP_STEPS as f32;
        for position in 0..STRIP_STEPS {
            let at = low + (high - low) * (position as f32 + 0.5f32) / STRIP_STEPS as f32;
            let left = rect.left() + position as f32 * step;
            let cell = Rect::from_x_y_ranges(left..=left + step + 0.5f32, rect.y_range());
            painter.rect_filled(cell, 0f32, get_oklch_color32(create_color(at)));
        }
        let x = rect.left() + (*value - low) / (high - low) * rect.width();
        let marker = Rect::from_center_size(egui::pos2(x, rect.center().y), Vec2::new(4f32, rect.height() + 2f32));
        ui.painter().rect_stroke(marker, 1f32, Stroke::new(1.5f32, Color32::WHITE), egui::StrokeKind::Outside);
        if (response.dragged() || response.clicked())
            && let Some(pointer) = response.interact_pointer_pos()
        {
            *value = low + ((pointer.x - rect.left()) / rect.width()).clamp(0f32, 1f32) * (high - low);
        }
        ui.add(DragValue::new(value).range(range).speed(speed).max_decimals(3));
    });
}
