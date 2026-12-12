//! Palette editor: dividing a palette into ranges by perceived lightness,
//! and changing its colors with a stack of steps, and making the extra
//! palettes of a PLAYPAL from them

mod app;
mod chart;
mod effects;
mod grid;
mod model;
mod player;
mod preview;
mod steps;
mod strips;

use std::path::PathBuf;

use clap::Parser;

#[derive(Parser, Debug)]
#[command(version, about = "Palette editor")]
struct Cli {
    /// Palette image: its pixels, row by row, are the colors by index.
    /// Without a palette, ranges or steps the files open last are opened
    /// again; without previews, the previews shown last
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
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("shade")
            .with_inner_size([1400f32, 860f32]),
        ..Default::default()
    };
    eframe::run_native(
        "pal-shade",
        options,
        Box::new(|context| Ok(Box::new(app::App::new(context.storage, cli.palette, cli.ranges, cli.steps, cli.preview)))),
    )
}
