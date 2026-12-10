//! Editor for recolor pipelines: a node graph with live previews of every
//! node's result

mod app;
mod document;
mod editor;
mod graph;
mod paint;
mod view;

use std::path::PathBuf;

use clap::Parser;
use recolor::args::{make_absolute, parse_pair};

#[derive(Parser, Debug)]
#[command(version, about = "Editor for recolor pipelines")]
struct Cli {
    /// A pipeline to open; without one the window starts empty
    pipeline: Option<PathBuf>,
    /// Sets a parameter: name=value (repeatable); editable in the window
    #[arg(long = "set", value_parser = parse_pair)]
    sets: Vec<(String, String)>,
}

fn main() -> eframe::Result {
    let cli = Cli::parse();
    let params = cli
        .sets
        .into_iter()
        .map(|(name, value)| (name, make_absolute(&value)))
        .collect();
    let app = app::App::new(cli.pipeline, params);
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("recolor")
            .with_inner_size([1280f32, 800f32]),
        ..Default::default()
    };
    eframe::run_native("recolor", options, Box::new(|_| Ok(Box::new(app))))
}
