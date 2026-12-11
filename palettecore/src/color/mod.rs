use image::Rgba;
use palette::{Clamp, IntoColor, Mix, Okhsla, Okhsva, Oklaba, Oklcha, Srgba, convert::FromColorUnclamped};
use serde::{Deserialize, Serialize};

mod lightness;

/// Immutable color which belongs to a Palette
/// Indexed operations are performed on this color
#[derive(Debug, Clone, Copy)]
pub struct PaletteColor {
    pub (crate) inner: Oklaba
}

impl From<ConvertibleColor> for PaletteColor {
    fn from(color: ConvertibleColor) -> Self {
        PaletteColor { inner: color.inner }
    }
}

/// Color on which non-indexed operations are performed
#[derive(Copy, Clone, Debug, Default)]
pub struct ConvertibleColor {
    pub inner: Oklaba
}

impl From<Rgba<f32>> for ConvertibleColor {
    fn from(rgba: Rgba<f32>) -> Self {
        ConvertibleColor {
            inner: palette::Srgba::from(rgba.0).into_color(),
        }
    }
}

impl From<Okhsla> for ConvertibleColor {
    fn from(okhsl: Okhsla) -> Self {
        ConvertibleColor {
            inner: Oklaba::from_color_unclamped(okhsl),
        }
    }
}

impl From<Oklcha> for ConvertibleColor {
    fn from(oklch: Oklcha) -> Self {
        ConvertibleColor {
            inner: Oklaba::from_color_unclamped(oklch),
        }
    }
}

impl From<Okhsva> for ConvertibleColor {
    fn from(okhsv: Okhsva) -> Self {
        ConvertibleColor {
            inner: Oklaba::from_color_unclamped(okhsv),
        }
    }
}

impl From<ConvertibleColor> for Rgba<f32> {
    fn from(color: ConvertibleColor) -> Self {
        let srgb = Srgba::from_color_unclamped(color.inner).clamp();
        Rgba(srgb.into_components().into())
    }
}

impl From<PaletteColor> for ConvertibleColor {
    fn from(value: PaletteColor) -> Self {
        ConvertibleColor { inner: value.inner }
    }
}

impl ConvertibleColor {
    pub fn new() -> ConvertibleColor {
        ConvertibleColor {
            inner: Oklaba::from_components((0f32, 0f32, 0f32, 1f32)),
        }
    }

    /// A color from 8-bit sRGB with alpha, as colors are saved
    pub fn from_rgba8(rgba: [u8; 4]) -> Self {
        ConvertibleColor::from(Rgba(rgba.map(|component| component as f32 / 255f32)))
    }

    /// 8-bit sRGB with alpha, as the color is saved
    pub fn get_rgba8(&self) -> [u8; 4] {
        let Rgba(components) = Rgba::<f32>::from(*self);
        components.map(|component| (component.clamp(0f32, 1f32) * 255f32).round() as u8)
    }

    pub fn set_alpha(mut self, value: &f32) -> Self {
        self.inner.alpha = *value;
        self
    }

    /// The color `amount` of the way towards `other` in Oklab, from 0
    /// (this color) to 1 (`other`)
    pub fn mix(&self, other: &ConvertibleColor, amount: f32) -> ConvertibleColor {
        ConvertibleColor {
            inner: self.inner.mix(other.inner, amount),
        }
    }

    /// Whether the color lies inside sRGB, within rounding
    pub fn is_in_gamut(&self) -> bool {
        let srgb = Srgba::from_color_unclamped(self.inner);
        let tolerance = 0.5f32 / 255f32;
        [srgb.red, srgb.green, srgb.blue]
            .iter()
            .all(|component| (-tolerance..=1f32 + tolerance).contains(component))
    }
}

/// A color as people pick it: Oklch lightness `l` (0 to 1), chroma `c` (0
/// and up, about 0.37 at most inside sRGB) and hue `h` in degrees
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OklchColor {
    pub l: f32,
    pub c: f32,
    pub h: f32,
}

impl From<OklchColor> for ConvertibleColor {
    fn from(color: OklchColor) -> Self {
        ConvertibleColor::from(Oklcha::new(color.l, color.c, color.h, 1f32))
    }
}

impl From<ConvertibleColor> for OklchColor {
    fn from(color: ConvertibleColor) -> Self {
        let oklch = Oklcha::from_color_unclamped(color.inner);
        OklchColor {
            l: oklch.l,
            c: oklch.chroma,
            h: oklch.hue.into_positive_degrees(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oklch_colors_convert_both_ways() {
        let gray = ConvertibleColor::from(OklchColor { l: 0.6, c: 0f32, h: 0f32 });
        let [red, green, blue, _] = gray.get_rgba8();
        assert!(red == green && green == blue, "{red} {green} {blue}");
        let color = OklchColor { l: 0.7, c: 0.1, h: 250f32 };
        let back = OklchColor::from(ConvertibleColor::from(color));
        assert!((back.l - 0.7).abs() < 1e-4 && (back.c - 0.1).abs() < 1e-4 && (back.h - 250f32).abs() < 1e-2, "{back:?}");
        assert!(ConvertibleColor::from(color).is_in_gamut());
        assert!(!ConvertibleColor::from(OklchColor { l: 0.5, c: 0.4, h: 140f32 }).is_in_gamut());
    }

    #[test]
    fn mixing_goes_from_one_color_to_the_other() {
        let black = ConvertibleColor::from_rgba8([0, 0, 0, 255]);
        let white = ConvertibleColor::from_rgba8([255, 255, 255, 255]);
        assert_eq!(black.mix(&white, 0f32).get_rgba8(), [0, 0, 0, 255]);
        assert_eq!(black.mix(&white, 1f32).get_rgba8(), [255, 255, 255, 255]);
        let middle = black.mix(&white, 0.5f32);
        assert!((middle.inner.l - 0.5f32).abs() < 1e-3);
    }
}
