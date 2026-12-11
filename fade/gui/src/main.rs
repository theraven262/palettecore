//! Colormap editor: how each range of a palette fades, with the colormap
//! it gives

mod app;
mod chart;
mod document;
mod edit;
mod preview;

use std::path::PathBuf;

use clap::Parser;

#[derive(Parser, Debug)]
#[command(version, about = "Colormap editor")]
pub struct Cli {
    /// Fade settings, which name their palette, range definitions and
    /// output; without it the last file open is opened again
    settings: Option<PathBuf>,
}

fn main() -> eframe::Result {
    let cli = Cli::parse();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("fade")
            .with_inner_size([1400f32, 860f32]),
        ..Default::default()
    };
    eframe::run_native(
        "pal-fade-gui",
        options,
        Box::new(|context| Ok(Box::new(app::App::new(context.storage, cli)))),
    )
}
