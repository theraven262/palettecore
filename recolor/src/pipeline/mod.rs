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

    /// The pipeline as RON text, one line per node and output. Comments
    /// are not kept
    pub fn create_text(&self) -> Result<String, String> {
        let config = ron::ser::PrettyConfig::new()
            .depth_limit(2)
            .compact_arrays(true)
            .extensions(ron::extensions::Extensions::IMPLICIT_SOME);
        let text = ron::ser::to_string_pretty(self, config).map_err(|error| error.to_string())?;
        // Pipeline::parse enables the extension itself; files name their
        // struct instead
        let body = text
            .lines()
            .skip_while(|line| line.starts_with("#!"))
            .collect::<Vec<_>>()
            .join("\n");
        Ok(format!("Pipeline{body}\n"))
    }

    /// Like `create_text`, keeping the comment lines that open
    /// `previous_text` (usually usage notes)
    pub fn create_text_with_header(&self, previous_text: &str) -> Result<String, String> {
        let header: String = previous_text
            .lines()
            .take_while(|line| line.trim_start().starts_with("//") || line.trim().is_empty())
            .map(|line| format!("{line}\n"))
            .collect();
        Ok(format!("{}{}", header.trim_start(), self.create_text()?))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn written_pipelines_read_back_unchanged() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("pipelines");
        for name in ["blend.ron", "remap.ron"] {
            let text = fs::read_to_string(dir.join(name)).unwrap();
            let pipeline = Pipeline::parse(&text).unwrap();
            let written = pipeline.create_text_with_header(&text).unwrap();
            assert_eq!(Pipeline::parse(&written).unwrap(), pipeline, "{name}");
            assert!(written.starts_with("//"), "{name} keeps its header");
            // Writing is stable
            assert_eq!(Pipeline::parse(&written).unwrap().create_text_with_header(&written).unwrap(), written);
        }
    }
}
