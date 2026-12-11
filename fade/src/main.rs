use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::Parser;
use pal_fade::colormap;
use pal_fade::settings::FadeSettings;
use palettecore::{LoadedImage, color_palette::Palette};

#[derive(Parser, Debug)]
#[command(version, about = "Colormap generator")]
struct Args {
    /// How each range fades: a .fade file
    #[arg(long)]
    settings: PathBuf,
    /// The palette image, instead of the one the settings name
    #[arg(short)]
    palette_path: Option<PathBuf>,
    /// The range definitions, instead of the ones the settings name
    #[arg(short)]
    definition_path: Option<PathBuf>,
    /// Where the colormap is written, instead of the settings' output
    #[arg(short)]
    savename: Option<PathBuf>,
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
    let settings = FadeSettings::load(&args.settings).map_err(|error| vec![error])?;
    let directory = args.settings.parent().unwrap_or(Path::new(""));
    // A path given on the command line wins over the file's, which is
    // relative to the file
    let choose = |given: Option<PathBuf>, stored: &Option<String>, what: &str, flag: &str| {
        given
            .or_else(|| stored.as_ref().map(|path| directory.join(path)))
            .ok_or_else(|| vec![format!("no {what}: give {flag} or set it in {}", args.settings.display())])
    };
    let palette_path = choose(args.palette_path, &settings.palette, "palette", "-p")?;
    let definition_path = choose(args.definition_path, &settings.definitions, "range definitions", "-d")?;
    let output = choose(args.savename, &settings.output, "output", "-s")?;
    let failed = |error: palettecore::color_palette::PaletteError| vec![error.to_string()];
    let palette = Palette::new(LoadedImage::load(&palette_path).map_err(failed)?, &definition_path).map_err(failed)?;
    let fades = settings.resolve(&palette).map_err(|problems| {
        let file = args.settings.display();
        problems.into_iter().map(|problem| format!("{file}: {problem}")).collect::<Vec<_>>()
    })?;
    let colormap = colormap::create_colormap(&palette, &fades).map_err(failed)?;
    palette.save_image(&colormap, &output).map_err(failed)
}
