mod dither;
mod edit;
mod format;
mod graph;
mod group;
mod layer;
mod noise;
mod number;
mod session;
mod template;
mod text;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub use format::{
    Amount, Direction, DitherPattern, Falloff, Input, InputSlot, Kind, MapSource, MirrorAxis, OP_GROUPS, Op, Output, OutputFormat,
    FileSource, GroupShape, PaintKind, PaletteSource, Pipeline, RonText, ShapeCache,
};
pub use edit::NodeFragment;
pub use group::{Expanded, GroupFile, create_setting};
pub use layer::Layer;
pub use number::{MathOp, Num, NumberSlot, NumberValue, RoundMode, SizeAxis};
pub use graph::Structure;
pub use session::{NodeError, NodeResult, Session, Value};
pub use text::{PathPartKind, Txt};

use palettecore::color_palette::ImageFormat;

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
    // Only what the outputs need counts: a missing file a Fallback
    // replaces is no failure. Blocked nodes repeat the failure of a node
    // before them, so each failed root is traced back to its cause
    let roots: Vec<&str> = pipeline
        .get_output_roots()
        .into_iter()
        .chain(dumps.iter().map(|dump| dump.node.as_str()))
        .collect();
    let mut failures: Vec<String> = vec![];
    for root in roots {
        let mut node = root;
        while let Some(Err(error)) = session.get_result(node) {
            match error {
                NodeError::Blocked { input, .. } => node = input,
                error => {
                    let failure = format!("node \"{node}\": {error}");
                    if !failures.contains(&failure) {
                        failures.push(failure);
                    }
                    break;
                }
            }
        }
    }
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
    fn parameters_keep_their_values() {
        let text = r#"Pipeline(palette: (image: "p", ranges: "r"), params: ["input", "out"], nodes: {}, outputs: {})"#;
        let mut pipeline = Pipeline::parse(text).unwrap();
        assert!(pipeline.get_param_values().is_empty());
        // Without values, the list form is kept
        assert!(pipeline.create_text().unwrap().contains(r#"params: ["input", "out"]"#));
        pipeline.params["input"] = "textures/WALL01.png".to_string();
        let written = pipeline.create_text().unwrap();
        assert!(written.contains(r#"params: {"#), "{written}");
        let read = Pipeline::parse(&written).unwrap();
        assert_eq!(read, pipeline);
        assert_eq!(read.get_param_values().len(), 1);
    }

    #[test]
    fn maps_are_pairs_or_paths() {
        let pipeline = Pipeline::parse(
            r#"Pipeline(palette: (image: "p", ranges: "r"), nodes: {
                "a": Load(path: "x"),
                "b": Remap(input: "a", map: [("Red", "Blue")]),
                "c": Remap(input: "a", map: "swap.map"),
            }, outputs: {})"#,
        )
        .unwrap();
        assert!(matches!(&pipeline.nodes["b"], Op::Remap { map: format::MapSource::Pairs(pairs), .. } if pairs.len() == 1));
        assert_eq!(pipeline.nodes["c"].get_file_templates(), ["swap.map"]);
        let written = pipeline.create_text().unwrap();
        assert!(written.contains(r#"map: [("Red", "Blue")]"#), "{written}");
        assert_eq!(Pipeline::parse(&written).unwrap(), pipeline);
    }

    #[test]
    fn text_settings_and_output_paths_read_back_unchanged() {
        let mut pipeline = Pipeline::parse(
            r#"Pipeline(palette: (image: "p", ranges: "r"), params: ["input", "out"], nodes: {
                "name": Text(value: "{input_stem}"),
                "path": Join(first: "{out}/", second: (node: "name")),
                "a": Load(path: "{input}"),
                "b": Load(path: (node: "path", value: "x.png")),
                "empty": Fill(width: 4, height: 4),
                "c": Fallback(kind: Image, input: "b", otherwise: "empty"),
            }, outputs: {"a": "{out}/a.png", "c": (path: (node: "path"))})"#,
        )
        .unwrap();
        assert_eq!(pipeline.outputs["c"].get_path_node(), Some("path"));
        assert_eq!(pipeline.get_output_roots(), ["a", "c", "path"]);
        assert_eq!(pipeline.get_output_path_sources(), [vec!["{out}/a.png"], vec!["{out}/", "{input_stem}"]]);
        let written = pipeline.create_text().unwrap();
        assert_eq!(Pipeline::parse(&written).unwrap(), pipeline, "{written}");
        // Disconnected, an output path goes back to its template
        let output = pipeline.outputs.get_mut("c").unwrap();
        output.set_path_node("");
        assert_eq!(*output, Output::Path(String::new()));
        output.set_path_node("name");
        assert_eq!(output.get_path_node(), Some("name"));
        // Old pipelines read Fill's index as set
        let old = Pipeline::parse(r#"Pipeline(palette: (image: "p", ranges: "r"), nodes: {"f": Fill(width: 1, height: 1, index: 3)}, outputs: {})"#).unwrap();
        assert!(matches!(&old.nodes["f"], Op::Fill { index: Some(Num::Value(3)), .. }));
    }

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
