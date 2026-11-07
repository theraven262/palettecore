use palette::{Clamp, IntoColor, IsWithinBounds, Oklaba, Srgba, WithAlpha, Xyz, cam16::{Cam16Jch, Parameters, StaticWp, Surround}, convert::FromColorUnclamped, white_point::D65};

use super::ConvertibleColor;

impl ConvertibleColor {
    fn cam16_parameters() -> Parameters<StaticWp<D65>, f32> {
        let mut parameters = Parameters::default_static_wp(40f32);
        parameters.background_luminance = 0.3f32;
        parameters.surround = Surround::Dim;
        parameters
    }

    pub fn generate_cam16(&self) -> Cam16Jch<f32> {
        let xyz: Xyz = self.inner.color.into_color();
        Cam16Jch::from_xyz(xyz, ConvertibleColor::cam16_parameters())
    }

    /// Helmholtz-Kohlrausch lightness boost (Hellwig & Fairchild 2022),
    /// which CAM16 lightness does not account for on its own
    fn hk_offset(hue: f32, chroma: f32) -> f32 {
        let h = hue.to_radians();
        let f = -0.160 * h.cos() + 0.132 * (2.0 * h).cos() - 0.405 * h.sin()
            + 0.080 * (2.0 * h).sin()
            + 0.792;
        f * chroma.powf(0.587)
    }

    /// Perceived lightness, CAM16 J with H-K correction, roughly 0..=100
    pub fn get_perceived_lightness(&self) -> f32 {
        let jch = self.generate_cam16();
        jch.lightness + ConvertibleColor::hk_offset(jch.hue.into_degrees(), jch.chroma)
    }

    /// Sets perceived lightness keeping CAM16 hue, reducing chroma if the
    /// result falls outside sRGB
    pub fn set_perceived_lightness(&mut self, target: f32) {
        let jch = self.generate_cam16();
        let hue = jch.hue.into_degrees();
        let parameters = ConvertibleColor::cam16_parameters();
        let solve = |chroma: f32| {
            let unclamped = target - ConvertibleColor::hk_offset(hue, chroma);
            let lightness = unclamped.clamp(0.0, 100.0);
            let srgb = Srgba::from_color_unclamped(
                Cam16Jch::new(lightness, chroma, hue).into_xyz(parameters),
            );
            // A target below the H-K boost would clamp J to 0 and give black,
            // so treat it as unreachable at this chroma
            (srgb, srgb.is_within_bounds() && unclamped >= 0.0)
        };

        let (mut srgb, valid) = solve(jch.chroma);
        if !valid {
            let mut low = 0f32;
            let mut high = jch.chroma;
            srgb = solve(low).0;
            while high - low > 0.01f32 {
                let mid = (low + high) / 2f32;
                let (candidate, valid) = solve(mid);
                if valid {
                    low = mid;
                    srgb = candidate;
                } else {
                    high = mid;
                }
            }
        }

        let alpha = self.inner.alpha;
        self.inner = Oklaba::from_color_unclamped(srgb.clamp()).with_alpha(alpha);
    }

    pub fn darken(&mut self, amount: f32) {
        self.set_perceived_lightness(self.get_perceived_lightness() * (1f32 - amount));
    }

    pub fn invert(&mut self) {
        self.set_perceived_lightness(100f32 - self.get_perceived_lightness());
    }

    pub fn lighten_fixed(&mut self, amount: f32) {
        self.set_perceived_lightness(self.get_perceived_lightness() + amount * 100f32);
    }
}
