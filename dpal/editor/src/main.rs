//! Palette editor: dividing a palette into ranges by perceived lightness,
//! and changing its colors with a stack of steps

mod app;
mod chart;
mod grid;
mod model;
mod preview;
mod steps;
mod strips;

use std::path::PathBuf;

use clap::Parser;

#[derive(Parser, Debug)]
#[command(version, about = "Palette editor")]
struct Cli {
    /// Palette image: its pixels, row by row, are the colors by index
    #[arg(long)]
    palette: Option<PathBuf>,
    /// Range definitions of the palette
    #[arg(long)]
    ranges: Option<PathBuf>,
    /// Color steps, which name their own palette and ranges
    #[arg(long)]
    steps: Option<PathBuf>,
    /// Textures or screenshots to see the colors on, or folders of them;
    /// may be given more than once
    #[arg(long)]
    preview: Vec<PathBuf>,
}

fn main() -> eframe::Result {
    let cli = Cli::parse();
    let app = app::App::new(cli.palette, cli.ranges, cli.steps, cli.preview);
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("dpal editor")
            .with_inner_size([1400f32, 860f32]),
        ..Default::default()
    };
    eframe::run_native("dpal-editor", options, Box::new(|_| Ok(Box::new(app))))
}
