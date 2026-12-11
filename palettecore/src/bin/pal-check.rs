//! pal-check <definitions.ranges> [--palette <image>]
//!               [--map <file.map> [--target <definitions.ranges> [--target-palette <image>]]]
//!
//! Checks range definitions (and optionally a mapping) without processing
//! any images. Without --palette the palette is assumed to have 256 colors.
//! A mapping without --target is checked as a mapping within one palette.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use palettecore::LoadedImage;
use palettecore::color_palette::{PaletteError, PaletteMapping, RangeSet};

const USAGE: &str = "usage: pal-check <definitions.ranges> [--palette <image>] \
[--map <file.map> [--target <definitions.ranges> [--target-palette <image>]]]";

#[derive(Default)]
struct Args {
    definitions: Option<PathBuf>,
    palette: Option<PathBuf>,
    map: Option<PathBuf>,
    target: Option<PathBuf>,
    target_palette: Option<PathBuf>,
}

fn parse_args() -> Result<Args, String> {
    // "validate" first, as the command once needed, is still accepted
    let mut raw = std::env::args().skip(1).peekable();
    if raw.peek().map(String::as_str) == Some("validate") {
        raw.next();
    }
    let mut args = Args::default();
    while let Some(arg) = raw.next() {
        let slot = match arg.as_str() {
            "--palette" => &mut args.palette,
            "--map" => &mut args.map,
            "--target" => &mut args.target,
            "--target-palette" => &mut args.target_palette,
            _ if arg.starts_with("--") => return Err(format!("unknown option {arg}\n{USAGE}")),
            _ => &mut args.definitions,
        };
        let value = match slot.is_none() && !arg.starts_with("--") {
            true => arg,
            false => raw.next().ok_or(format!("{arg} needs a value\n{USAGE}"))?,
        };
        *slot = Some(PathBuf::from(value));
    }
    if args.definitions.is_none() {
        return Err(USAGE.to_string());
    }
    Ok(args)
}

fn get_palette_len(palette: &Option<PathBuf>) -> Result<usize, PaletteError> {
    match palette {
        Some(path) => {
            let image = LoadedImage::load(path)?;
            Ok(image.get_width() * image.get_height())
        }
        None => Ok(256),
    }
}

fn load_ranges(definitions: &Path, palette: &Option<PathBuf>) -> Result<RangeSet, PaletteError> {
    let ranges = RangeSet::load(definitions, get_palette_len(palette)?)?;
    println!(
        "ok: {} defines {} ranges covering {} colors",
        definitions.display(),
        ranges.get_range_count(),
        ranges.get_palette_len()
    );
    Ok(ranges)
}

fn validate(args: &Args) -> Result<(), PaletteError> {
    let source = load_ranges(args.definitions.as_ref().unwrap(), &args.palette)?;
    let Some(map) = &args.map else {
        return Ok(());
    };
    match &args.target {
        Some(target) => {
            let target = load_ranges(target, &args.target_palette)?;
            PaletteMapping::load_between(map, &source, &target)?;
        }
        None => {
            PaletteMapping::load_within(map, &source)?;
        }
    }
    println!("ok: {}", map.display());
    Ok(())
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    match validate(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            ExitCode::FAILURE
        }
    }
}
