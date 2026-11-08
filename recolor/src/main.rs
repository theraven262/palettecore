use clap::{Parser, Subcommand};
use dpal::{
    LoadedImage,
    color_palette::{Palette, PaletteError, PaletteMapping},
};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::ExitCode,
    thread,
};

use recolor::pipeline::{Dump, Pipeline, Structure, format_problems, run_pipeline};

#[derive(Parser, Debug)]
#[command(version, about = "Indexed texture pipelines")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Runs a pipeline file
    Run {
        pipeline: PathBuf,
        /// Sets a parameter: name=value (repeatable)
        #[arg(long = "set", value_parser = parse_pair)]
        sets: Vec<(String, String)>,
        /// Runs once per file in a directory, setting the parameter: name=directory
        #[arg(long, value_parser = parse_pair)]
        batch: Option<(String, String)>,
        /// Also saves a node, masks as grayscale: node=path (repeatable)
        #[arg(long = "dump", value_parser = parse_pair)]
        dumps: Vec<(String, String)>,
    },
    /// Checks a pipeline file without processing images
    Validate {
        pipeline: PathBuf,
        /// Sets a parameter: name=value (repeatable)
        #[arg(long = "set", value_parser = parse_pair)]
        sets: Vec<(String, String)>,
    },
    /// Swaps ranges of every image in a directory (the original recolor)
    Remap {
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
    },
}

fn parse_pair(value: &str) -> Result<(String, String), String> {
    value
        .split_once('=')
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .ok_or_else(|| format!("expected name=value, found \"{value}\""))
}

/// Parameter values are paths given relative to the working directory
fn make_absolute(value: &str) -> String {
    std::path::absolute(value)
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| value.to_string())
}

fn list_files(directory: &Path) -> Result<Vec<PathBuf>, String> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(directory)
        .map_err(|error| format!("cannot read {}: {error}", directory.display()))?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.is_file())
        .collect();
    files.sort();
    Ok(files)
}

/// Runs `task` for every item on its own thread, reporting failures;
/// returns the number of failures
fn run_parallel<T: Sync, E: std::fmt::Display + Send>(
    items: &[T],
    describe: impl Fn(&T) -> String + Sync,
    task: impl Fn(&T) -> Result<(), E> + Sync,
) -> usize {
    thread::scope(|s| {
        let handles: Vec<_> = items
            .iter()
            .map(|item| (item, s.spawn(|| task(item))))
            .collect();
        handles
            .into_iter()
            .map(|(item, handle)| match handle.join() {
                Ok(Ok(())) => false,
                Ok(Err(error)) => {
                    eprintln!("error: {}: {error}", describe(item));
                    true
                }
                Err(_) => {
                    eprintln!("error: {} panicked", describe(item));
                    true
                }
            })
            .filter(|failed| *failed)
            .count()
    })
}

fn load_pipeline(path: &Path, dumps: &[String]) -> Result<(Pipeline, Structure), String> {
    let pipeline = Pipeline::load(path)?;
    let mut structure = pipeline.check_structure(dumps);
    // Editors evaluate unfinished pipelines, but a run needs something to
    // write
    if pipeline.outputs.is_empty() {
        let problem = "the pipeline has no outputs".to_string();
        match &mut structure {
            Ok(_) => structure = Err(vec![problem]),
            Err(problems) => problems.push(problem),
        }
    }
    let structure = structure
        .map_err(|problems| format!("invalid pipeline {}:{}", path.display(), format_problems(&problems)))?;
    structure
        .unused
        .iter()
        .for_each(|node| eprintln!("warning: node \"{node}\" is not used by any output"));
    Ok((pipeline, structure))
}

fn get_base_dir(pipeline_path: &Path) -> PathBuf {
    std::path::absolute(pipeline_path)
        .ok()
        .and_then(|path| path.parent().map(Path::to_path_buf))
        .unwrap_or_default()
}

fn run(
    pipeline_path: &Path,
    sets: Vec<(String, String)>,
    batch: Option<(String, String)>,
    dumps: Vec<(String, String)>,
) -> Result<ExitCode, String> {
    let dump_nodes: Vec<String> = dumps.iter().map(|(node, _)| node.clone()).collect();
    let (pipeline, structure) = load_pipeline(pipeline_path, &dump_nodes)?;
    let base_dir = get_base_dir(pipeline_path);
    let dumps: Vec<Dump> = dumps
        .into_iter()
        .map(|(node, path)| Dump {
            node,
            path: make_absolute(&path),
        })
        .collect();
    let params: HashMap<String, String> = sets
        .into_iter()
        .map(|(name, value)| (name, make_absolute(&value)))
        .collect();

    let Some((batch_param, directory)) = batch else {
        for path in run_pipeline(&pipeline, &structure, &base_dir, params, &dumps)? {
            println!("Wrote {}", path.display());
        }
        return Ok(ExitCode::SUCCESS);
    };

    // Every output must depend on the batch parameter, or runs would
    // overwrite each other's results
    let (whole, stem) = (format!("{{{batch_param}}}"), format!("{{{batch_param}_stem}}"));
    let has_fixed_path = pipeline
        .outputs
        .values()
        .map(|output| output.get_path())
        .chain(dumps.iter().map(|dump| dump.path.as_str()))
        .any(|path| !path.contains(&whole) && !path.contains(&stem));
    if has_fixed_path {
        return Err(format!(
            "in batch mode every output and dump path must contain {whole} or {stem}"
        ));
    }
    let files = list_files(&PathBuf::from(&directory))?;
    let failures = run_parallel(
        &files,
        |file| file.display().to_string(),
        |file| {
            let mut params = params.clone();
            params.insert(batch_param.clone(), file.display().to_string());
            run_pipeline(&pipeline, &structure, &base_dir, params, &dumps).map(|written| {
                println!("{} -> {}", file.display(), written.iter().map(|path| path.display().to_string()).collect::<Vec<_>>().join(", "));
            })
        },
    );
    Ok(report_failures(failures, files.len()))
}

fn validate(pipeline_path: &Path, sets: Vec<(String, String)>) -> Result<ExitCode, String> {
    let (pipeline, structure) = load_pipeline(pipeline_path, &[])?;
    let params: HashMap<String, String> = sets
        .into_iter()
        .map(|(name, value)| (name, make_absolute(&value)))
        .collect();
    let mut problems = pipeline.check_params(&params, false);
    if problems.is_empty() {
        problems = pipeline.check_resources(&get_base_dir(pipeline_path), &params);
    }
    if !problems.is_empty() {
        return Err(format!(
            "invalid pipeline {}:{}",
            pipeline_path.display(),
            format_problems(&problems)
        ));
    }
    println!(
        "ok: {} ({} nodes, {} evaluated for {} outputs)",
        pipeline_path.display(),
        pipeline.nodes.len(),
        structure.order.len(),
        pipeline.outputs.len()
    );
    Ok(ExitCode::SUCCESS)
}

fn remap_image(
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

fn remap(
    palette_path: &str,
    definition_path: &str,
    remap_path: &str,
    target_path: &str,
    source_path: &str,
) -> Result<ExitCode, String> {
    let palette = Palette::new(
        LoadedImage::load(Path::new(palette_path)).map_err(|error| error.to_string())?,
        Path::new(definition_path),
    )
    .map_err(|error| error.to_string())?;
    let mapping = PaletteMapping::load_within(Path::new(remap_path), palette.get_range_set())
        .map_err(|error| error.to_string())?;
    let files = list_files(Path::new(source_path))?;
    let failures = run_parallel(
        &files,
        |file| file.display().to_string(),
        |file| {
            println!("Converting {}", file.display());
            remap_image(&palette, &mapping, file, Path::new(target_path))
        },
    );
    Ok(report_failures(failures, files.len()))
}

fn report_failures(failures: usize, total: usize) -> ExitCode {
    match failures {
        0 => ExitCode::SUCCESS,
        _ => {
            eprintln!("{failures} of {total} images failed");
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    let result = match Cli::parse().command {
        Command::Run {
            pipeline,
            sets,
            batch,
            dumps,
        } => run(&pipeline, sets, batch, dumps),
        Command::Validate { pipeline, sets } => validate(&pipeline, sets),
        Command::Remap {
            palette_path,
            definition_path,
            remap_path,
            target_path,
            source_path,
        } => remap(
            &palette_path,
            &definition_path,
            &remap_path,
            &target_path,
            &source_path,
        ),
    };
    result.unwrap_or_else(|error| {
        eprintln!("error: {error}");
        ExitCode::FAILURE
    })
}
