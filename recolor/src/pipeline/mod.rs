mod format;
mod graph;
mod run;
mod template;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub use format::Pipeline;
pub use graph::Structure;

use dpal::color_palette::ImageFormat;

impl Pipeline {
    pub fn load(path: &Path) -> Result<Pipeline, String> {
        let text = fs::read_to_string(path)
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        // Optional fields take a bare value instead of Some(...)
        ron::Options::default()
            .with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME)
            .from_str(&text)
            .map_err(|error| format!("cannot parse {}: {error}", path.display()))
    }
}

/// A node to save besides the outputs, for inspection
pub struct Dump {
    pub node: String,
    pub path: String,
}

/// Runs the pipeline once for one set of parameters, returning the paths
/// written
pub fn run_pipeline(
    pipeline: &Pipeline,
    structure: &Structure,
    base_dir: &Path,
    params: HashMap<String, String>,
    dumps: &[Dump],
) -> Result<Vec<PathBuf>, String> {
    let prepared = pipeline
        .prepare(base_dir, params, true)
        .map_err(|problems| format_problems(&problems))?;
    let values = prepared.evaluate(&structure.order)?;
    let mut written = prepared.write_outputs(&values)?;
    for dump in dumps {
        // Dump paths come from the command line, so they are not relative
        // to the pipeline file
        let path = prepared.expand_path(&dump.path)?;
        prepared.save_value(&values[&dump.node], &path, ImageFormat::Auto)?;
        written.push(path);
    }
    Ok(written)
}

pub fn format_problems(problems: &[String]) -> String {
    problems
        .iter()
        .map(|problem| format!("\n  - {problem}"))
        .collect()
}
