//! Palette editor: dividing a palette into ranges by perceived lightness

mod app;
mod chart;
mod grid;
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
}

fn main() -> eframe::Result {
    let cli = Cli::parse();
    let app = app::App::new(cli.palette, cli.ranges);
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("dpal editor")
            .with_inner_size([1400f32, 860f32]),
        ..Default::default()
    };
    eframe::run_native("dpal-editor", options, Box::new(|_| Ok(Box::new(app))))
}
