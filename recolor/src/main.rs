use clap::Parser;
use dpal::{
    LoadedImage, color_palette::{Palette, PaletteError, PaletteMapping},
};
use std::{path::PathBuf, thread};


#[derive(Parser, Debug)]
#[command(version, about = "Palette Range Swapper")]
struct Args {
    #[arg(short)]
    palette_path: String,
    #[arg(short)]
    definition_path: String,
    #[arg(short)]
    remap_path: String,
    #[arg(short)]
    target_path: String,
    #[arg(short)]
    source_path: String,
}

fn main() -> Result<(), PaletteError> {

    let args = Args::parse();

    let source_path = PathBuf::from(args.source_path);
    let target_path = PathBuf::from(args.target_path);
    let palette = Palette::new(
        LoadedImage::from(PathBuf::from(args.palette_path)),
        PathBuf::from(args.definition_path),
    )?;
    let remap_path = PathBuf::from(args.remap_path);

    thread::scope(|s| {
        for image_file in std::fs::read_dir(source_path).unwrap() {
            if image_file.as_ref().unwrap().path().is_file() {
                s.spawn(|| {
                    let image_file = image_file.unwrap();
                    println!("Converting {}", image_file.file_name().to_str().unwrap());
                    let mut filepath = target_path.clone();
                    filepath.push(image_file.file_name());
                    filepath.set_extension("png");
                    let mut image= palette.quantise_image(LoadedImage::from(image_file.path()));
                    palette.remap_image(&mut image, PaletteMapping::new(remap_path.clone()));
                    palette.save_image(
                        &image,
                        filepath,
                    );
                });
            }
        }
    });
    Ok(())
}
