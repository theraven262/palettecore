//! Painting on a Paint node's layer in the preview

use eframe::egui::{self, Color32, PointerButton, Pos2, Rect, Sense, Stroke, StrokeKind, TextureHandle, Vec2};

#[derive(Clone, Copy, PartialEq)]
pub enum Tool {
    Pencil,
    Eraser,
    /// Takes the index under the pointer as the brush
    Picker,
}

/// Brush settings kept between frames
pub struct PaintState {
    pub tool: Tool,
    /// Palette index painted on image layers
    pub index: u8,
    /// Node whose result is shown instead of the layer, to paint while
    /// watching it
    pub view: Option<String>,
    /// Pixel of the previous frame of a stroke, to join with a line
    last: Option<(i64, i64)>,
}

impl Default for PaintState {
    fn default() -> Self {
        PaintState {
            tool: Tool::Pencil,
            index: 0,
            view: None,
            last: None,
        }
    }
}

pub enum PaintAction {
    /// A stroke starts: one undo step
    Begin,
    /// Sets pixels to a value; None erases
    Paint { pixels: Vec<(usize, usize)>, value: Option<u8> },
    Pick(u8),
}

/// What the canvas shows and paints on
pub struct Canvas<'a> {
    pub width: usize,
    pub height: usize,
    pub zoom: usize,
    /// Drawn bottom to top
    pub textures: Vec<&'a TextureHandle>,
    /// Value painted by the pencil: the brush index, or set for masks
    pub pencil_value: u8,
    /// The index shown at a pixel, for the picker
    pub pick: &'a dyn Fn(usize, usize) -> Option<u8>,
}

/// Pixels on the line from `from` to `to`, both included
fn get_line(from: (i64, i64), to: (i64, i64)) -> Vec<(i64, i64)> {
    let (dx, dy) = ((to.0 - from.0).abs(), -(to.1 - from.1).abs());
    let (step_x, step_y) = ((to.0 - from.0).signum(), (to.1 - from.1).signum());
    let (mut x, mut y, mut error) = (from.0, from.1, dx + dy);
    let mut pixels = vec![];
    loop {
        pixels.push((x, y));
        if (x, y) == to {
            return pixels;
        }
        let doubled = 2 * error;
        if doubled >= dy {
            error += dy;
            x += step_x;
        }
        if doubled <= dx {
            error += dx;
            y += step_y;
        }
    }
}

/// Shows the canvas; returns what the user painted and the hovered pixel
pub fn show_canvas(
    ui: &mut egui::Ui,
    state: &mut PaintState,
    canvas: &Canvas,
) -> (Vec<PaintAction>, Option<(usize, usize)>) {
    let mut actions = vec![];
    let mut hovered = None;
    let zoom = canvas.zoom as f32;
    egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
        let size = Vec2::new(canvas.width as f32 * zoom, canvas.height as f32 * zoom);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
        let painter = ui.painter_at(rect);
        crate::document::paint_checkerboard(&painter, rect);
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1f32, 1f32));
        for texture in &canvas.textures {
            painter.image(texture.id(), rect, uv, Color32::WHITE);
        }

        let get_pixel = |position: Pos2| -> (i64, i64) {
            (
                ((position.x - rect.min.x) / zoom).floor() as i64,
                ((position.y - rect.min.y) / zoom).floor() as i64,
            )
        };
        let inside = |(x, y): (i64, i64)| x >= 0 && y >= 0 && (x as usize) < canvas.width && (y as usize) < canvas.height;
        if let Some(pointer) = response.hover_pos() {
            let pixel = get_pixel(pointer);
            if inside(pixel) {
                hovered = Some((pixel.0 as usize, pixel.1 as usize));
                let min = rect.min + Vec2::new(pixel.0 as f32 * zoom, pixel.1 as f32 * zoom);
                painter.rect_stroke(
                    Rect::from_min_size(min, Vec2::splat(zoom)),
                    0f32,
                    Stroke::new(1f32, Color32::WHITE),
                    StrokeKind::Inside,
                );
            }
        }

        // Painting goes on while a button is held on the canvas; the
        // secondary button always erases
        let down = response.is_pointer_button_down_on();
        let erasing = ui.input(|input| input.pointer.button_down(PointerButton::Secondary));
        let tool = match erasing {
            true => Tool::Eraser,
            false => state.tool,
        };
        let pointer = response.interact_pointer_pos().or(response.hover_pos());
        match (tool, down, pointer) {
            (Tool::Picker, true, Some(pointer)) if state.last.is_none() => {
                let pixel = get_pixel(pointer);
                if inside(pixel)
                    && let Some(index) = (canvas.pick)(pixel.0 as usize, pixel.1 as usize)
                {
                    actions.push(PaintAction::Pick(index));
                }
                state.last = Some(pixel);
            }
            (Tool::Pencil | Tool::Eraser, true, Some(pointer)) => {
                let pixel = get_pixel(pointer);
                if state.last.is_none() {
                    actions.push(PaintAction::Begin);
                }
                let pixels: Vec<(usize, usize)> = get_line(state.last.unwrap_or(pixel), pixel)
                    .into_iter()
                    .filter(|pixel| inside(*pixel))
                    .map(|(x, y)| (x as usize, y as usize))
                    .collect();
                let value = match tool {
                    Tool::Pencil => Some(canvas.pencil_value),
                    _ => None,
                };
                if !pixels.is_empty() {
                    actions.push(PaintAction::Paint { pixels, value });
                }
                state.last = Some(pixel);
            }
            _ => (),
        }
        if !down {
            state.last = None;
        }
    });
    (actions, hovered)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_join_the_pixels_of_a_stroke() {
        assert_eq!(get_line((0, 0), (3, 1)), [(0, 0), (1, 0), (2, 1), (3, 1)]);
        assert_eq!(get_line((2, 2), (2, 2)), [(2, 2)]);
        assert_eq!(get_line((0, 3), (0, 0)).len(), 4);
    }
}
