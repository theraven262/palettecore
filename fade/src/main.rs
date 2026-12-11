use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;
use palettecore::{LoadedImage, color_palette::Palette};

mod colormap;
mod settings;

use crate::settings::FadeSettings;

#[derive(Parser, Debug)]
#[command(version, about = "Colormap generator")]
struct Args {
    #[arg(short)]
    palette_path: PathBuf,
    #[arg(short)]
    definition_path: PathBuf,
    /// How each range fades: a .fade file
    #[arg(long)]
    settings: PathBuf,
    #[arg(short)]
    savename: PathBuf,
}

fn main() -> ExitCode {
    match run(Args::parse()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(problems) => {
            problems.iter().for_each(|problem| eprintln!("pal-fade: {problem}"));
            ExitCode::FAILURE
        }
    }
}

fn run(args: Args) -> Result<(), Vec<String>> {
    let failed = |error: palettecore::color_palette::PaletteError| vec![error.to_string()];
    let palette = Palette::new(LoadedImage::load(&args.palette_path).map_err(failed)?, &args.definition_path)
        .map_err(failed)?;
    let fades = FadeSettings::load(&args.settings)
        .map_err(|error| vec![error])?
        .resolve(&palette)
        .map_err(|problems| {
            let file = args.settings.display();
            problems.into_iter().map(|problem| format!("{file}: {problem}")).collect::<Vec<_>>()
        })?;
    let colormap = colormap::create_colormap(&palette, &fades).map_err(failed)?;
    palette.save_image(&colormap, &args.savename).map_err(failed)
}
