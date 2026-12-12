//! Editor for flow pipelines: a node graph with live previews of every
//! node's result

mod app;
mod document;
mod editor;
mod graph;
mod paint;
mod view;

use std::path::PathBuf;

use clap::Parser;
use pal_flow::args::{make_absolute, parse_pair};

#[derive(Parser, Debug)]
#[command(version, about = "Editor for flow pipelines")]
struct Cli {
    /// A pipeline to open; without one the pipeline open last is opened
    /// again, if it still exists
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
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("flow")
            .with_inner_size([1280f32, 800f32]),
        ..Default::default()
    };
    eframe::run_native(
        "pal-flow-gui",
        options,
        Box::new(|context| Ok(Box::new(app::App::new(context.storage, cli.pipeline, params)))),
    )
}
