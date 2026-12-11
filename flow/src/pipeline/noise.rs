//! Fixed noise: a value per pixel from its position and palette index, so
//! a pixel that stays the same gets the same noise in every run and frame

/// Mixes the bits of `value`; the "lowbias32" integer hash. Never change
/// it or `get_noise`: saved pipelines must keep giving the same results
fn mix(mut value: u32) -> u32 {
    value ^= value >> 16;
    value = value.wrapping_mul(0x7feb_352d);
    value ^= value >> 15;
    value = value.wrapping_mul(0x846c_a68b);
    value ^ (value >> 16)
}

/// A value from 0 to 1 (exclusive), evenly spread, for the pixel at
/// (x, y) with palette index `index`
pub fn get_noise(x: usize, y: usize, index: usize, seed: u32) -> f32 {
    let hash = mix(seed ^ mix(x as u32 ^ mix(y as u32 ^ mix(index as u32))));
    // The top 24 bits, which an f32 holds exactly, at the middle of their step
    ((hash >> 8) as f32 + 0.5) / (1u32 << 24) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_is_fixed_and_spread() {
        // Changing these values would change saved pipelines' results
        assert_eq!(mix(1), 0x6889_90c0);
        assert_eq!(mix(12345), 0x912e_fcf7);
        assert_eq!(get_noise(3, 5, 7, 0), 0.10051587);
        assert_eq!(get_noise(3, 5, 7, 0), get_noise(3, 5, 7, 0));
        assert_ne!(get_noise(3, 5, 7, 0), get_noise(3, 5, 8, 0));
        assert_ne!(get_noise(3, 5, 7, 0), get_noise(3, 5, 7, 1));
        let values: Vec<f32> = (0..64 * 64).map(|i| get_noise(i % 64, i / 64, 0, 0)).collect();
        assert!(values.iter().all(|value| (0f32..1f32).contains(value)));
        let mean = values.iter().sum::<f32>() / values.len() as f32;
        assert!((mean - 0.5).abs() < 0.02, "mean {mean}");
    }
}
