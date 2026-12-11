//! Painting on a Paint node's layer in the preview

use std::collections::HashSet;

use eframe::egui::{self, Color32, PointerButton, TextureHandle};

use crate::view::{ViewState, show_view};

#[derive(Clone, Copy, PartialEq)]
pub enum Tool {
    Pencil,
    Eraser,
    /// Fills the connected region under the pointer; with Shift, every
    /// pixel of its kind
    Fill,
    Line,
    /// Filled; with Shift, the outline
    Rectangle,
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
    /// Pixel of the previous frame while a button is held, unwrapped
    last: Option<(i64, i64)>,
    /// Where a line or rectangle started
    anchor: Option<(i64, i64)>,
}

impl Default for PaintState {
    fn default() -> Self {
        PaintState {
            tool: Tool::Pencil,
            index: 0,
            view: None,
            last: None,
            anchor: None,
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
    /// Drawn bottom to top
    pub textures: Vec<&'a TextureHandle>,
    /// Value painted by the pencil: the brush index, or set for masks
    pub pencil_value: u8,
    /// The index shown at a pixel, for the picker
    pub pick: &'a dyn Fn(usize, usize) -> Option<u8>,
    /// Pixels with the same value here belong to one fill region
    pub region: &'a dyn Fn(usize, usize) -> u64,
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

/// Pixels of the rectangle with corners `from` and `to`
fn get_rectangle(from: (i64, i64), to: (i64, i64), outline: bool) -> Vec<(i64, i64)> {
    let (left, right) = (from.0.min(to.0), from.0.max(to.0));
    let (top, bottom) = (from.1.min(to.1), from.1.max(to.1));
    (top..=bottom)
        .flat_map(|y| (left..=right).map(move |x| (x, y)))
        .filter(|(x, y)| !outline || *x == left || *x == right || *y == top || *y == bottom)
        .collect()
}

/// The connected pixels around `start` with its region value; with `wrap`
/// the canvas edges connect
fn get_flood(start: (usize, usize), width: usize, height: usize, wrap: bool, region: &dyn Fn(usize, usize) -> u64) -> Vec<(usize, usize)> {
    let target = region(start.0, start.1);
    let mut seen: HashSet<(usize, usize)> = HashSet::from([start]);
    let mut pending = vec![start];
    while let Some((x, y)) = pending.pop() {
        let (x, y) = (x as i64, y as i64);
        for (next_x, next_y) in [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)] {
            let next = match wrap {
                true => (next_x.rem_euclid(width as i64) as usize, next_y.rem_euclid(height as i64) as usize),
                false if next_x < 0 || next_y < 0 || next_x >= width as i64 || next_y >= height as i64 => continue,
                false => (next_x as usize, next_y as usize),
            };
            if !seen.contains(&next) && region(next.0, next.1) == target {
                seen.insert(next);
                pending.push(next);
            }
        }
    }
    seen.into_iter().collect()
}

/// Shows the canvas; returns what the user painted and the hovered pixel
pub fn show_canvas(
    ui: &mut egui::Ui,
    state: &mut PaintState,
    view: &mut ViewState,
    canvas: &Canvas,
) -> (Vec<PaintAction>, Option<(usize, usize)>) {
    let mut actions = vec![];
    let hovered = show_view(ui, view, canvas.width, canvas.height, &canvas.textures, true, |ui, frame, response, painter| {
        let place_all = |pixels: Vec<(i64, i64)>| -> Vec<(usize, usize)> {
            let mut placed: Vec<(usize, usize)> = pixels.into_iter().filter_map(|pixel| frame.place(pixel)).collect();
            placed.sort_unstable();
            placed.dedup();
            placed
        };
        let pointer = response
            .interact_pointer_pos()
            .or(response.hover_pos())
            .map(|position| frame.get_pixel(position));
        // A button held on the canvas paints; the secondary button erases.
        // The middle button pans
        let down = response.is_pointer_button_down_on() && !ui.input(|input| input.pointer.middle_down());
        let (erasing, shift) = ui.input(|input| (input.pointer.button_down(PointerButton::Secondary), input.modifiers.shift));
        let value = match erasing || state.tool == Tool::Eraser {
            true => None,
            false => Some(canvas.pencil_value),
        };
        let starting = down && state.last.is_none();
        match (state.tool, down, pointer) {
            (Tool::Picker, true, Some(pixel)) if starting && !erasing => {
                if let Some((x, y)) = frame.place(pixel)
                    && let Some(index) = (canvas.pick)(x, y)
                {
                    actions.push(PaintAction::Pick(index));
                }
            }
            (Tool::Fill, true, Some(pixel)) if starting => {
                if let Some(start) = frame.place(pixel) {
                    let pixels = match shift {
                        true => {
                            let target = (canvas.region)(start.0, start.1);
                            (0..canvas.height)
                                .flat_map(|y| (0..canvas.width).map(move |x| (x, y)))
                                .filter(|(x, y)| (canvas.region)(*x, *y) == target)
                                .collect()
                        }
                        false => get_flood(start, canvas.width, canvas.height, frame.is_wrapping(), canvas.region),
                    };
                    actions.push(PaintAction::Begin);
                    actions.push(PaintAction::Paint { pixels, value });
                }
            }
            (Tool::Pencil | Tool::Eraser | Tool::Picker, true, Some(pixel)) if state.tool != Tool::Picker || erasing => {
                if starting {
                    actions.push(PaintAction::Begin);
                }
                let pixels = place_all(get_line(state.last.unwrap_or(pixel), pixel));
                if !pixels.is_empty() {
                    actions.push(PaintAction::Paint { pixels, value });
                }
            }
            (Tool::Line | Tool::Rectangle, true, Some(pixel)) => {
                let anchor = *state.anchor.get_or_insert(pixel);
                let shape = match state.tool {
                    Tool::Line => get_line(anchor, pixel),
                    _ => get_rectangle(anchor, pixel, shift),
                };
                // Shown until released
                let color = match value {
                    Some(_) => Color32::from_rgba_unmultiplied(255, 255, 255, 110),
                    None => Color32::from_rgba_unmultiplied(0, 0, 0, 140),
                };
                for pixel in &shape {
                    painter.rect_filled(frame.get_screen_rect(*pixel), 0f32, color);
                }
            }
            _ => (),
        }
        if down {
            state.last = pointer;
        } else {
            // A released line or rectangle is painted
            if let (Some(anchor), Some(end)) = (state.anchor.take(), state.last) {
                let shape = match state.tool {
                    Tool::Line => get_line(anchor, end),
                    _ => get_rectangle(anchor, end, shift),
                };
                let value = match ui.input(|input| input.pointer.secondary_released()) || state.tool == Tool::Eraser {
                    true => None,
                    false => Some(canvas.pencil_value),
                };
                actions.push(PaintAction::Begin);
                actions.push(PaintAction::Paint {
                    pixels: place_all(shape),
                    value,
                });
            }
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

    #[test]
    fn rectangles_are_filled_or_outlined() {
        assert_eq!(get_rectangle((2, 2), (0, 0), false).len(), 9);
        assert_eq!(get_rectangle((0, 0), (2, 2), true).len(), 8);
    }

    #[test]
    fn floods_stay_in_their_region_and_wrap_if_asked() {
        // A 4×1 canvas: regions 1 1 0 1
        let region = |x: usize, _: usize| if x == 2 { 0 } else { 1 };
        let mut flood = get_flood((0, 0), 4, 1, false, &region);
        flood.sort_unstable();
        assert_eq!(flood, [(0, 0), (1, 0)]);
        let mut wrapped = get_flood((0, 0), 4, 1, true, &region);
        wrapped.sort_unstable();
        assert_eq!(wrapped, [(0, 0), (1, 0), (3, 0)]);
    }
}
