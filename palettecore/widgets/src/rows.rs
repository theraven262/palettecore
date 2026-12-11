use egui::{Sense, TextStyle, UiBuilder, Vec2};

/// A box of `rows` lines of text at full width that keeps its height
/// whatever is put in it, so what follows stays in place; content that
/// does not fit is clipped
pub fn show_fixed_rows(ui: &mut egui::Ui, rows: usize, add_contents: impl FnOnce(&mut egui::Ui)) {
    let row = ui.text_style_height(&TextStyle::Body) + ui.spacing().item_spacing.y;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), row * rows as f32), Sense::hover());
    // A child takes no room of its own: only the box above does
    let mut child = ui.new_child(UiBuilder::new().max_rect(rect));
    child.set_clip_rect(rect.intersect(ui.clip_rect()));
    add_contents(&mut child);
}
