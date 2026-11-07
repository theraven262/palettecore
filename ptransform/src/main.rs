use std::{
    path::{Path, PathBuf},
    process::ExitCode,
    thread,
};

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
    /// Scales the source palette's perceived lightness by 1 + this before mapping
    #[arg(short = 'c', long, default_value = "0.175")]
    brighten: f32,
    #[arg(long)]
    target_path: String,
    #[arg(long)]
    mapping_path: String,
    #[arg(long)]
    image_directory: String,
    #[arg(long)]
    target_directory: String,
}

fn convert_image(
    image_palette: &Palette,
    source_palette: &Palette,
    image_path: &Path,
    target_directory: &Path,
) -> Result<(), PaletteError> {
    let mut target_path = target_directory.join(image_path.file_name().unwrap_or_default());
    target_path.set_extension("png");
    source_palette.save_image(
        &image_palette.quantise_image(&LoadedImage::load(image_path)?),
        &target_path,
    )
}

fn main() -> Result<ExitCode, Box<dyn std::error::Error>> {
    let args = Args::parse();
    let target_palette = Palette::new(
        LoadedImage::load(&PathBuf::from(args.target_palette_path))?,
        &PathBuf::from(args.target_definition_path),
    )?;
    let image_palette = Palette::new(
        LoadedImage::load(&PathBuf::from(args.palette_path))?,
        &PathBuf::from(args.definition_path),
    )?;
    let mapping = PaletteMapping::load_between(
        &PathBuf::from(args.mapping_path),
        image_palette.get_range_set(),
        target_palette.get_range_set(),
    )?;
    let source_palette = image_palette
        .clone()
        .brighten(args.brighten)
        .transform_into(&mapping, &target_palette)?;

    source_palette.save_self(&PathBuf::from(args.target_path))?;

    let image_directory = PathBuf::from(args.image_directory);
    let target_directory = PathBuf::from(args.target_directory);
    let image_paths: Vec<PathBuf> = std::fs::read_dir(&image_directory)
        .map_err(|error| format!("cannot read {}: {error}", image_directory.display()))?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_file())
        .collect();

    let failures = thread::scope(|s| {
        let handles: Vec<_> = image_paths
            .iter()
            .map(|image_path| {
                let (image_palette, source_palette) = (&image_palette, &source_palette);
                let target_directory = &target_directory;
                s.spawn(move || {
                    println!("Converting {}", image_path.display());
                    convert_image(image_palette, source_palette, image_path, target_directory)
                })
            })
            .collect();
        handles
            .into_iter()
            .zip(&image_paths)
            .map(|(handle, image_path)| match handle.join() {
                Ok(Ok(())) => false,
                Ok(Err(error)) => {
                    eprintln!("error: {error}");
                    true
                }
                Err(_) => {
                    eprintln!("error: converting {} panicked", image_path.display());
                    true
                }
            })
            .filter(|failed| *failed)
            .count()
    });

    match failures {
        0 => Ok(ExitCode::SUCCESS),
        _ => {
            eprintln!("{failures} of {} images failed", image_paths.len());
            Ok(ExitCode::FAILURE)
        }
    }
}
