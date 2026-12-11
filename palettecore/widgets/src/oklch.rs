use egui::{Color32, DragValue, Id, Rect, Sense, Stroke, Vec2};
use palettecore::color::{ConvertibleColor, OklchColor};

/// The most chroma the picker offers; sRGB reaches about 0.32
const MAX_CHROMA: f32 = 0.37;
const STRIP_SIZE: Vec2 = Vec2::new(220f32, 16f32);
/// Steps a strip is painted in
const STRIP_STEPS: usize = 64;
/// Samples searched for the nearest value inside sRGB along a channel
const SNAP_SAMPLES: usize = 512;

/// The color as shown, clipped into sRGB
pub fn get_oklch_color32(color: OklchColor) -> Color32 {
    let [red, green, blue, _] = ConvertibleColor::from(color).get_rgba8();
    Color32::from_rgb(red, green, blue)
}

fn is_in_gamut(color: OklchColor) -> bool {
    ConvertibleColor::from(color).is_in_gamut()
}

/// One of the three channels of an Oklch color
#[derive(Clone, Copy, PartialEq)]
enum Channel {
    L,
    C,
    H,
}

impl Channel {
    fn get_range(self) -> (f32, f32) {
        match self {
            Channel::L => (0f32, 1f32),
            Channel::C => (0f32, MAX_CHROMA),
            Channel::H => (0f32, 360f32),
        }
    }

    fn get(self, color: &OklchColor) -> f32 {
        match self {
            Channel::L => color.l,
            Channel::C => color.c,
            Channel::H => color.h,
        }
    }

    fn set(self, color: OklchColor, value: f32) -> OklchColor {
        match self {
            Channel::L => OklchColor { l: value, ..color },
            Channel::C => OklchColor { c: value, ..color },
            Channel::H => OklchColor { h: value, ..color },
        }
    }
}

/// `color` brought inside sRGB after `channel` was changed: that channel
/// moves to the nearest value inside, and where it has none, chroma is
/// reduced until the color fits
fn snap_into_gamut(color: OklchColor, channel: Channel) -> OklchColor {
    if is_in_gamut(color) {
        return color;
    }
    let (low, high) = channel.get_range();
    let wanted = channel.get(&color);
    let nearest = (0..=SNAP_SAMPLES)
        .map(|sample| low + (high - low) * sample as f32 / SNAP_SAMPLES as f32)
        .filter(|value| is_in_gamut(channel.set(color, *value)))
        .min_by(|a, b| (a - wanted).abs().total_cmp(&(b - wanted).abs()));
    if let Some(inside) = nearest {
        // Closer to the edge between the sample inside and the wanted value
        let (mut inside, mut outside) = (inside, wanted);
        for _ in 0..20 {
            let middle = (inside + outside) / 2f32;
            match is_in_gamut(channel.set(color, middle)) {
                true => inside = middle,
                false => outside = middle,
            }
        }
        return channel.set(color, inside);
    }
    let (mut inside, mut outside) = (0f32, color.c);
    for _ in 0..24 {
        let middle = (inside + outside) / 2f32;
        match is_in_gamut(OklchColor { c: middle, ..color }) {
            true => inside = middle,
            false => outside = middle,
        }
    }
    OklchColor { c: inside, ..color }
}

/// An Oklch color picker: a swatch, then lightness, chroma and hue, each a
/// strip showing what changing it alone gives, to click or drag on, with a
/// number beside it. Parts of a strip outside sRGB are left out, and a
/// value chosen there snaps to the nearest one inside. True when the
/// color changed
pub fn edit_oklch(ui: &mut egui::Ui, color: &mut OklchColor) -> bool {
    let before = *color;
    let mut changed = None;
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(52f32), Sense::hover());
        ui.painter().rect_filled(rect, 3f32, get_oklch_color32(*color));
        ui.vertical(|ui| {
            for (channel, label, speed) in [(Channel::L, "L", 0.002), (Channel::C, "C", 0.001), (Channel::H, "H", 0.5)] {
                if edit_channel(ui, label, color, channel, speed) {
                    changed = Some(channel);
                }
            }
        });
    });
    if let Some(channel) = changed {
        *color = snap_into_gamut(*color, channel);
    }
    if !is_in_gamut(*color) {
        ui.weak("outside sRGB: shown clipped");
    }
    *color != before
}

/// An Oklch picker for a color stored as 8-bit sRGB. The Oklch values are
/// kept between frames under `id`, so small changes are not lost to
/// rounding; true when the stored color changed
pub fn edit_oklch_rgb8(ui: &mut egui::Ui, id: Id, rgb: &mut [u8; 3]) -> bool {
    let [red, green, blue] = *rgb;
    let from_rgb = || OklchColor::from(ConvertibleColor::from_rgba8([red, green, blue, 255]));
    let kept: Option<(OklchColor, [u8; 3])> = ui.data(|data| data.get_temp(id));
    // The kept values hold only while they still give the stored color
    let mut color = match kept {
        Some((color, stored)) if stored == *rgb => color,
        _ => from_rgb(),
    };
    if edit_oklch(ui, &mut color) {
        let [red, green, blue, _] = ConvertibleColor::from(color).get_rgba8();
        *rgb = [red, green, blue];
    }
    ui.data_mut(|data| data.insert_temp(id, (color, *rgb)));
    [red, green, blue] != *rgb
}

/// A strip of what `channel` alone would give, painted only inside sRGB,
/// with a marker at the value, and the value as a number; true when it
/// changed
fn edit_channel(ui: &mut egui::Ui, label: &str, color: &mut OklchColor, channel: Channel, speed: f64) -> bool {
    let (low, high) = channel.get_range();
    let current = *color;
    let mut value = channel.get(color);
    let before = value;
    ui.horizontal(|ui| {
        ui.label(label);
        let (rect, response) = ui.allocate_exact_size(STRIP_SIZE, Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        let step = rect.width() / STRIP_STEPS as f32;
        for position in 0..STRIP_STEPS {
            let at = low + (high - low) * (position as f32 + 0.5f32) / STRIP_STEPS as f32;
            let sample = channel.set(current, at);
            if !is_in_gamut(sample) {
                continue;
            }
            let left = rect.left() + position as f32 * step;
            let cell = Rect::from_x_y_ranges(left..=left + step + 0.5f32, rect.y_range());
            painter.rect_filled(cell, 0f32, get_oklch_color32(sample));
        }
        painter.rect_stroke(rect, 1f32, Stroke::new(1f32, Color32::from_gray(70)), egui::StrokeKind::Inside);
        let x = rect.left() + (value - low) / (high - low) * rect.width();
        let marker = Rect::from_center_size(egui::pos2(x, rect.center().y), Vec2::new(4f32, rect.height() + 2f32));
        ui.painter().rect_stroke(marker, 1f32, Stroke::new(1.5f32, Color32::WHITE), egui::StrokeKind::Outside);
        if (response.dragged() || response.clicked())
            && let Some(pointer) = response.interact_pointer_pos()
        {
            value = low + ((pointer.x - rect.left()) / rect.width()).clamp(0f32, 1f32) * (high - low);
        }
        ui.add(DragValue::new(&mut value).range(low..=high).speed(speed).max_decimals(3));
    });
    *color = channel.set(*color, value);
    value != before
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_outside_srgb_snap_to_the_nearest_inside() {
        // Chroma beyond what this lightness and hue allow comes back to the
        // edge
        let snapped = snap_into_gamut(OklchColor { l: 0.7, c: 0.35, h: 250f32 }, Channel::C);
        assert!(is_in_gamut(snapped));
        assert!(snapped.c > 0.1 && snapped.c < 0.35, "{snapped:?}");
        assert!(!is_in_gamut(OklchColor { c: snapped.c + 0.01, ..snapped }));
        // A lightness where this chroma does not fit moves towards one where
        // it does
        let snapped = snap_into_gamut(OklchColor { l: 0.98, c: 0.15, h: 140f32 }, Channel::L);
        assert!(is_in_gamut(snapped) && snapped.l < 0.98 && (snapped.c - 0.15).abs() < 1e-6, "{snapped:?}");
        // No hue fits this chroma at this lightness: the chroma is reduced
        let snapped = snap_into_gamut(OklchColor { l: 0.5, c: 0.36, h: 100f32 }, Channel::H);
        assert!(is_in_gamut(snapped) && snapped.c < 0.36, "{snapped:?}");
        // Colors inside stay as they are
        let inside = OklchColor { l: 0.5, c: 0.05, h: 30f32 };
        assert_eq!(snap_into_gamut(inside, Channel::L), inside);
    }
}
