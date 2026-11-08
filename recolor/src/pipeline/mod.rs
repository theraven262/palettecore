mod format;
mod graph;
mod session;
mod template;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub use format::{
    Amount, Direction, Input, Kind, MirrorAxis, Op, Output, OutputFormat, PaletteSource, Pipeline,
};
pub use graph::Structure;
pub use session::{NodeError, NodeResult, Session, Value};

use dpal::color_palette::ImageFormat;

impl Pipeline {
    pub fn load(path: &Path) -> Result<Pipeline, String> {
        let text = fs::read_to_string(path)
            .map_err(|error| format!("cannot read {}: {error}", path.display()))?;
        Pipeline::parse(&text).map_err(|error| format!("cannot parse {}: {error}", path.display()))
    }

    pub fn parse(text: &str) -> Result<Pipeline, String> {
        // Optional fields take a bare value instead of Some(...)
        ron::Options::default()
            .with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME)
            .from_str(text)
            .map_err(|error| error.to_string())
    }
}

/// A node to save besides the outputs, for inspection
pub struct Dump {
    pub node: String,
    pub path: String,
}

/// Runs the pipeline once for one set of parameters, returning the paths
/// written; stops at the first failing node
pub fn run_pipeline(
    pipeline: &Pipeline,
    structure: &Structure,
    base_dir: &Path,
    params: HashMap<String, String>,
    dumps: &[Dump],
) -> Result<Vec<PathBuf>, String> {
    let problems = pipeline.check_params(&params, true);
    if !problems.is_empty() {
        return Err(format_problems(&problems));
    }
    let mut session = Session::new(base_dir);
    session.set_params(params);
    session.evaluate(pipeline, &structure.order)?;
    // Blocked nodes only repeat the failure of a node before them
    let failures: Vec<String> = structure
        .order
        .iter()
        .filter_map(|node| match session.get_result(node) {
            Some(Err(NodeError::Failed(problem))) => Some(format!("node \"{node}\": {problem}")),
            _ => None,
        })
        .collect();
    match failures.as_slice() {
        [] => (),
        [failure] => return Err(failure.clone()),
        _ => return Err(format_problems(&failures)),
    }
    let mut written = session.write_outputs(pipeline)?;
    for dump in dumps {
        // Dump paths come from the command line, so they are not relative
        // to the pipeline file
        let path = session.expand_path(&dump.path)?;
        session.save_node(&dump.node, &path, ImageFormat::Auto)?;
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
