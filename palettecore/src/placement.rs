/// Where a secondary image sits on the primary image of an operation.
/// The secondary image's top left corner lands at (x, y); with `wrap` it
/// repeats in every direction, otherwise pixels outside it are not covered
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placement {
    pub x: i64,
    pub y: i64,
    pub wrap: bool,
}

impl Default for Placement {
    fn default() -> Self {
        Placement {
            x: 0,
            y: 0,
            wrap: true,
        }
    }
}

impl Placement {
    /// Position within a `width`×`height` secondary image of the pixel
    /// covering primary pixel (x, y), if any
    pub fn locate(&self, x: usize, y: usize, width: usize, height: usize) -> Option<usize> {
        if width == 0 || height == 0 {
            return None;
        }
        let (width, height) = (width as i64, height as i64);
        let (source_x, source_y) = (x as i64 - self.x, y as i64 - self.y);
        let (source_x, source_y) = match self.wrap {
            true => (source_x.rem_euclid(width), source_y.rem_euclid(height)),
            false if (0..width).contains(&source_x) && (0..height).contains(&source_y) => {
                (source_x, source_y)
            }
            false => return None,
        };
        Some((source_y * width + source_x) as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_by_default_and_clips_without_wrap() {
        let wrapped = Placement { x: 1, y: 0, wrap: true };
        assert_eq!(wrapped.locate(0, 0, 4, 2), Some(3));
        assert_eq!(wrapped.locate(5, 3, 4, 2), Some(4 + 0));
        let clipped = Placement { x: 1, y: 0, wrap: false };
        assert_eq!(clipped.locate(0, 0, 4, 2), None);
        assert_eq!(clipped.locate(4, 1, 4, 2), Some(4 + 3));
        assert_eq!(clipped.locate(5, 1, 4, 2), None);
    }
}
