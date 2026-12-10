//! Mapping editor: maps a source palette's ranges to a target palette's,
//! with the transforms of the source lightness, and shows what each
//! source color becomes

mod app;
mod edit;
mod graph;
mod model;
mod preview;

use std::path::PathBuf;

use clap::Parser;

#[derive(Parser, Debug)]
#[command(version, about = "Palette mapping editor")]
pub struct Cli {
    /// Source palette image: its pixels, row by row, are the colors by index
    #[arg(long)]
    source_palette: Option<PathBuf>,
    /// Range definitions of the source palette
    #[arg(long)]
    source_ranges: Option<PathBuf>,
    #[arg(long)]
    target_palette: Option<PathBuf>,
    #[arg(long)]
    target_ranges: Option<PathBuf>,
    /// Mapping file: transforms and range pairs
    #[arg(long)]
    mapping: Option<PathBuf>,
    /// Textures in the source palette to see converted, or folders of
    /// them; may be given more than once
    #[arg(long)]
    texture: Vec<PathBuf>,
}

fn main() -> eframe::Result {
    let cli = Cli::parse();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("ptransform")
            .with_inner_size([1500f32, 900f32]),
        ..Default::default()
    };
    eframe::run_native(
        "ptransform-gui",
        options,
        Box::new(|context| Ok(Box::new(app::App::new(context.storage, cli)))),
    )
}
