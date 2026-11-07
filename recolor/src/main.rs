use clap::Parser;
use dpal::{
    LoadedImage,
    color_palette::{Palette, PaletteError, PaletteMapping},
};
use std::{
    path::{Path, PathBuf},
    process::ExitCode,
    thread,
};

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

fn recolor_image(
    palette: &Palette,
    mapping: &PaletteMapping,
    image_path: &Path,
    target_directory: &Path,
) -> Result<(), PaletteError> {
    let mut target_path = target_directory.join(image_path.file_name().unwrap_or_default());
    target_path.set_extension("png");
    let image = palette.quantise_image(&LoadedImage::load(image_path)?);
    palette.save_image(&palette.remap_image(&image, mapping), &target_path)
}

fn main() -> Result<ExitCode, Box<dyn std::error::Error>> {
    let args = Args::parse();

    let source_path = PathBuf::from(args.source_path);
    let target_path = PathBuf::from(args.target_path);
    let palette = Palette::new(
        LoadedImage::load(&PathBuf::from(args.palette_path))?,
        &PathBuf::from(args.definition_path),
    )?;
    let mapping = PaletteMapping::load_within(&PathBuf::from(args.remap_path), palette.get_range_set())?;

    let image_paths: Vec<PathBuf> = std::fs::read_dir(&source_path)
        .map_err(|error| format!("cannot read {}: {error}", source_path.display()))?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_file())
        .collect();

    let failures = thread::scope(|s| {
        let handles: Vec<_> = image_paths
            .iter()
            .map(|image_path| {
                let (palette, mapping, target_path) = (&palette, &mapping, &target_path);
                s.spawn(move || {
                    println!("Converting {}", image_path.display());
                    recolor_image(palette, mapping, image_path, target_path)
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
