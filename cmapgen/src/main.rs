use clap::Parser;
use dpal::{
    LoadedImage,
    color_palette::{Palette, PaletteError},
};
mod colormap;
use std::path::PathBuf;

use crate::colormap::{Colormap, Falloff};

#[derive(Parser, Debug)]
#[command(version, about = "Colormap generator")]
struct Args {
    #[arg(short)]
    palette_path: String,
    #[arg(short)]
    definition_path: String,
    #[arg(short)]
    savename: String,
    #[arg(short, long, default_value = "0")]
    black_min_distance: Option<f32>,
    #[arg(long, value_enum, default_value = "linear")]
    falloff: Option<Falloff>,
    #[arg(long, default_value = "0.25")]
    exponent: Option<f32>,
    #[arg(long, default_value = "0")]
    dark_level: Option<f32>,
    #[arg(long, default_value = "Grayscale")]
    dark_range_name: Option<String>,
    #[arg(long, default_value = "Grayscale")]
    invuln_range_name: Option<String>
}

fn main() -> Result<(), PaletteError> {
    let args = Args::parse();

    let palette_array = Palette::new(
        LoadedImage::from(PathBuf::from(args.palette_path)),
        PathBuf::from(args.definition_path),
    )?;

    Colormap::new(
        &palette_array,
        args.dark_range_name.unwrap().into(),
        args.invuln_range_name.unwrap().into(),
        args.falloff.unwrap().into(),
        args.exponent.unwrap().into(),
        args.dark_level.unwrap(),
        args.black_min_distance.unwrap()
    )?
    .save(&palette_array, PathBuf::from(args.savename));

    Ok(())
}
