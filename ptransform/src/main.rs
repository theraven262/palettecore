use std::{path::PathBuf, thread};

use clap::Parser;
use dpal::{
    LoadedImage,
    color_palette::{Palette, PaletteError, PaletteMapping},
};
#[derive(Parser, Debug)]
#[command(version, about = "Palette Transformer")]
struct Args {
    #[arg(long)]
    target_palette_path: String,
    #[arg(long)]
    target_definition_path: String,
    #[arg(short)]
    palette_path: String,
    #[arg(short)]
    definition_path: String,
    #[arg(short, default_value = "0.175")]
    contrast: f32,
    #[arg(long)]
    target_path: String,
    #[arg(long)]
    mapping_path: String,
    #[arg(long)]
    image_directory: String,
    #[arg(long)]
    target_directory: String,
}

fn main() -> Result<(), PaletteError> {
    let args = Args::parse();
    let target_palette = Palette::new(
        LoadedImage::from(PathBuf::from(args.target_palette_path)),
        args.target_definition_path.into(),
    )?;
    let mut source_palette = Palette::new(
        LoadedImage::from(PathBuf::from(args.palette_path.clone())),
        args.definition_path.clone().into(),
    )?;
    let image_palette = Palette::new(
        LoadedImage::from(PathBuf::from(args.palette_path)),
        args.definition_path.into(),
    )?;
    source_palette.contrast(args.contrast);
    //target_palette.draw_comparison(&source_palette, args.vis_target_path.into());

    let mapping = PaletteMapping::new(PathBuf::from(args.mapping_path));
    source_palette = source_palette.transform_into(mapping, target_palette)?;

    source_palette.save_self(PathBuf::from(args.target_path));

    let image_directory = PathBuf::from(args.image_directory);
    let target_directory = PathBuf::from(args.target_directory);

    thread::scope(|s| {
        for image_file in std::fs::read_dir(image_directory).unwrap() {
            if image_file.as_ref().unwrap().path().is_file() {
                s.spawn(|| {
                    let image_file = image_file.unwrap();
                    println!("Converting {}", image_file.file_name().to_str().unwrap());
                    let mut filepath = target_directory.clone();
                    filepath.push(image_file.file_name());
                    filepath.set_extension("png");
                    source_palette.save_image(
                        &image_palette.quantise_image(LoadedImage::from(image_file.path())),
                        filepath,
                    );
                });
            }
        }
    });

    Ok(())
}
