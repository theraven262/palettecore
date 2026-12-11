use image::Rgba;
use palette::{Clamp, IntoColor, Okhsla, Okhsva, Oklaba, Oklcha, Srgba, convert::FromColorUnclamped};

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
}
