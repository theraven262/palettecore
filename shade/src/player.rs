//! Playing the PLAYPAL effects as the game shows them, at 35 tics a second

use std::time::Instant;

use eframe::egui;
use palettecore::palette_edit::{Animation, PlaypalLayout, TICS_PER_SECOND};

pub struct Player {
    /// The layout's animations with their settings
    animations: Vec<Animation>,
    layout: Option<PlaypalLayout>,
    chosen: usize,
    frames: Vec<usize>,
    /// The tic shown; None when the player shows nothing and the chosen
    /// palette is shown instead
    tic: Option<usize>,
    /// When playing: the time and tic it started from
    started: Option<(Instant, usize)>,
    looping: bool,
}

impl Player {
    pub fn new() -> Self {
        Player {
            animations: vec![],
            layout: None,
            chosen: 0,
            frames: vec![],
            tic: None,
            started: None,
            looping: false,
        }
    }

    /// The palette the player shows, if any
    pub fn get_palette(&self) -> Option<usize> {
        self.frames.get(self.tic?).copied()
    }

    fn stop(&mut self) {
        self.tic = None;
        self.started = None;
    }

    /// Moves to the tic the time says; the time, not the frames drawn,
    /// keeps the speed right when frames are dropped
    fn advance(&mut self, ctx: &egui::Context) {
        let Some((start, first)) = self.started else {
            return;
        };
        let tic = first + (start.elapsed().as_secs_f64() * TICS_PER_SECOND) as usize;
        match (tic < self.frames.len(), self.looping) {
            (true, _) => self.tic = Some(tic),
            (false, true) => self.tic = Some(tic % self.frames.len()),
            (false, false) => {
                self.stop();
                return;
            }
        }
        ctx.request_repaint();
    }
}

pub fn show_player(ui: &mut egui::Ui, player: &mut Player, layout: PlaypalLayout) {
    if player.layout != Some(layout) {
        player.layout = Some(layout);
        player.animations = Animation::create_all(layout);
        player.chosen = 0;
        player.stop();
    }
    let before = player.animations.get(player.chosen).copied();
    ui.horizontal_wrapped(|ui| {
        ui.label("Play");
        let names: Vec<&str> = player.animations.iter().map(|animation| animation.get_name()).collect();
        egui::ComboBox::from_id_salt("animation")
            .selected_text(names.get(player.chosen).copied().unwrap_or(""))
            .show_ui(ui, |ui| {
                for (position, name) in names.iter().enumerate() {
                    ui.selectable_value(&mut player.chosen, position, *name);
                }
            });
        if let Some(animation) = player.animations.get_mut(player.chosen) {
            edit_animation(ui, animation);
        }
    });
    let now = player.animations.get(player.chosen).copied();
    if now != before || player.frames.is_empty() {
        player.frames = now.map(Animation::create_frames).unwrap_or_default();
        if player.tic.is_some_and(|tic| tic >= player.frames.len()) {
            player.stop();
        }
    }
    player.advance(ui.ctx());
    let last = player.frames.len().saturating_sub(1);
    ui.horizontal_wrapped(|ui| {
        let playing = player.started.is_some();
        if ui.button(if playing { "Pause" } else { "Play" }).clicked() {
            match playing {
                true => player.started = None,
                false => {
                    let from = player.tic.filter(|tic| *tic < last).unwrap_or(0);
                    player.tic = Some(from);
                    player.started = Some((Instant::now(), from));
                }
            }
        }
        if ui
            .add_enabled(player.tic.is_some(), egui::Button::new("Stop"))
            .on_hover_text("show the palette chosen above again")
            .clicked()
        {
            player.stop();
        }
        ui.checkbox(&mut player.looping, "Loop");
        let mut tic = player.tic.unwrap_or(0);
        let response = ui.add(egui::Slider::new(&mut tic, 0..=last).show_value(false));
        if response.changed() {
            player.tic = Some(tic);
            player.started = None;
        }
        match player.get_palette() {
            Some(palette) => ui.label(format!(
                "tic {tic} / {} · {:.2} s · palette {palette}",
                player.frames.len(),
                tic as f64 / TICS_PER_SECOND
            )),
            None => ui.weak(format!("{} tics", player.frames.len())),
        };
    });
}

/// The setting an animation depends on, if it has one
fn edit_animation(ui: &mut egui::Ui, animation: &mut Animation) {
    let (label, value, range, hint) = match animation {
        Animation::Damage { amount } => ("damage", amount, 1..=100, "the damage taken; the game counts up to 100"),
        Animation::Pickup { items } => ("items", items, 1..=10, "items picked up at once"),
        Animation::RadiationSuit { seconds } => ("seconds left", seconds, 1..=60, "the suit lasts 60 seconds"),
        Animation::Poison { amount } => ("poison", amount, 1..=100, "the poison taken; the game counts up to 100"),
        Animation::Frozen { damage } => ("damage", damage, 1..=100, "the damage of the freezing hit"),
        Animation::Berserk | Animation::Wraithverge | Animation::Bloodscourge => return,
    };
    ui.label(label);
    ui.add(egui::DragValue::new(value).range(range)).on_hover_text(hint);
}
