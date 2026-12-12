use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use pal_fade::colormap;
use pal_fade::output::{COLORMAP_LUMP, FOGMAP_LUMP, SavedMap, save_maps};
use pal_fade::settings::FadeSettings;
use palettecore::{LoadedImage, color_palette::Palette};

#[derive(Parser, Debug)]
#[command(version, about = "Colormap generator", args_conflicts_with_subcommands = true)]
struct Args {
    #[command(subcommand)]
    command: Option<Command>,
    /// How each range fades: a .fade file
    #[arg(long)]
    settings: Option<PathBuf>,
    /// The palette image, instead of the one the settings name
    #[arg(short)]
    palette_path: Option<PathBuf>,
    /// The range definitions, instead of the ones the settings name
    #[arg(short)]
    definition_path: Option<PathBuf>,
    /// Where the colormap is written, instead of the settings' output
    #[arg(short)]
    savename: Option<PathBuf>,
    /// Where the colormap with fog is written, instead of the settings'
    /// fog_output
    #[arg(long)]
    fog_output: Option<PathBuf>,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Writes capture_index.wad and capture_light.wad: load one after the
    /// game's WADs, take a screenshot, then the same frame with the other,
    /// to preview colormaps on the scene in pal-fade-gui
    CaptureWads {
        /// The folder to write them in
        directory: PathBuf,
    },
}

fn main() -> ExitCode {
    let args = Args::parse();
    let result = match args.command {
        Some(Command::CaptureWads { directory }) => write_capture_wads(&directory),
        None => run(args),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(problems) => {
            problems.iter().for_each(|problem| eprintln!("pal-fade: {problem}"));
            ExitCode::FAILURE
        }
    }
}

fn write_capture_wads(directory: &Path) -> Result<(), Vec<String>> {
    let failed = |error: palettecore::wad::WadError| vec![error.to_string()];
    let (index, light) = pal_fade::capture::create_capture_wads().map_err(failed)?;
    index.write(&directory.join("capture_index.wad")).map_err(failed)?;
    light.write(&directory.join("capture_light.wad")).map_err(failed)
}

fn run(args: Args) -> Result<(), Vec<String>> {
    let Some(settings_path) = &args.settings else {
        return Err(vec!["give --settings with a .fade file, or a command such as capture-wads".to_string()]);
    };
    let settings = FadeSettings::load(settings_path).map_err(|error| vec![error])?;
    let directory = settings_path.parent().unwrap_or(Path::new(""));
    // A path given on the command line wins over the file's, which is
    // relative to the file
    let choose = |given: Option<PathBuf>, stored: &Option<String>, what: &str, flag: &str| {
        given
            .or_else(|| stored.as_ref().map(|path| directory.join(path)))
            .ok_or_else(|| vec![format!("no {what}: give {flag} or set it in {}", settings_path.display())])
    };
    let palette_path = choose(args.palette_path, &settings.palette, "palette", "-p")?;
    let definition_path = choose(args.definition_path, &settings.definitions, "range definitions", "-d")?;
    let output = choose(args.savename, &settings.output, "output", "-s")?;
    let failed = |error: palettecore::color_palette::PaletteError| vec![error.to_string()];
    let palette = Palette::new(LoadedImage::load(&palette_path).map_err(failed)?, &definition_path).map_err(failed)?;
    let fades = settings.resolve(&palette).map_err(|problems| {
        let file = settings_path.display();
        problems.into_iter().map(|problem| format!("{file}: {problem}")).collect::<Vec<_>>()
    })?;
    let fog_output = args
        .fog_output
        .or_else(|| settings.fog_output.as_ref().map(|path| directory.join(path)));
    let mut maps = vec![SavedMap {
        image: colormap::create_colormap(&palette, &fades, false).map_err(failed)?,
        path: output,
        lump: COLORMAP_LUMP,
    }];
    match fog_output {
        Some(fog_output) => maps.push(SavedMap {
            image: colormap::create_colormap(&palette, &fades, true).map_err(failed)?,
            path: fog_output,
            lump: FOGMAP_LUMP,
        }),
        None => {
            if fades.values().any(|fade| fade.fog.is_some()) {
                eprintln!("pal-fade: the settings have fog but no fog output, so no fog map is written");
            }
        }
    }
    save_maps(&palette, &maps).map_err(|error| vec![error])
}
