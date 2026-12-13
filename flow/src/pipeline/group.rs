//! Groups: the nodes of a group file used as one node. Before evaluation,
//! every Group node is replaced by copies of its group's nodes, named
//! `group node/inner node`, so evaluation, caching and errors work on
//! plain nodes. Other nodes read a group's first output by the group
//! node's name, and any output by `group node/output`

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use super::format::{GroupShape, Kind, Op, Pipeline, RonText, ShapeCache};
use super::number::Num;

/// A group file: nodes, where `Input` nodes take what the node using the
/// group connects, the nodes given out as outputs, and the node settings
/// the group exposes
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename = "Group", deny_unknown_fields)]
pub struct GroupFile {
    pub nodes: IndexMap<String, Op>,
    /// Nodes given out, the first being the group's own result
    pub outputs: Vec<String>,
    /// Exposed settings: name, then the node and the field it sets
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub settings: IndexMap<String, (String, String)>,
    /// Node positions in editors
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub layout: IndexMap<String, (i32, i32)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collapsed: Vec<String>,
}

impl GroupFile {
    pub fn load(path: &Path) -> Result<GroupFile, String> {
        let text = fs::read_to_string(path).map_err(|error| format!("cannot read group {}: {error}", path.display()))?;
        GroupFile::parse(&text).map_err(|error| format!("cannot parse group {}: {error}", path.display()))
    }

    pub fn parse(text: &str) -> Result<GroupFile, String> {
        ron::Options::default()
            .with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME)
            .from_str(text)
            .map_err(|error| error.to_string())
    }

    pub fn create_text(&self) -> Result<String, String> {
        let config = ron::ser::PrettyConfig::new()
            .depth_limit(2)
            .compact_arrays(true)
            .struct_names(true)
            .extensions(ron::extensions::Extensions::IMPLICIT_SOME);
        let text = ron::ser::to_string_pretty(self, config).map_err(|error| error.to_string())?;
        let body: Vec<&str> = text.lines().skip_while(|line| line.starts_with("#!")).collect();
        Ok(body.join("\n") + "\n")
    }

    /// The group's inputs, its Input nodes, in file order
    pub fn get_inputs(&self) -> Vec<(&str, Kind)> {
        self.nodes
            .iter()
            .filter_map(|(name, op)| match op {
                Op::Input { kind } => Some((name.as_str(), *kind)),
                _ => None,
            })
            .collect()
    }
}

/// The top-level fields of a node as RON: its type name and `field:value`
/// texts, in order
fn split_fields(op: &Op) -> Result<(String, Vec<String>), String> {
    let text = ron::to_string(op).map_err(|error| error.to_string())?;
    let open = text.find('(').ok_or("a node without fields")?;
    let inner = &text[open + 1..text.len() - 1];
    let mut fields = vec![];
    let (mut depth, mut in_string, mut escaped, mut start) = (0i32, false, false, 0usize);
    for (position, character) in inner.char_indices() {
        match (in_string, escaped, character) {
            (true, true, _) => escaped = false,
            (true, false, '\\') => escaped = true,
            (true, false, '"') => in_string = false,
            (true, false, _) => (),
            (false, _, '"') => in_string = true,
            (false, _, '(' | '[' | '{') => depth += 1,
            (false, _, ')' | ']' | '}') => depth -= 1,
            (false, _, ',') if depth == 0 => {
                fields.push(inner[start..position].to_string());
                start = position + 1;
            }
            _ => (),
        }
    }
    if start < inner.len() {
        fields.push(inner[start..].to_string());
    }
    Ok((text[..open].to_string(), fields))
}

impl Op {
    /// The value of a field as RON, None when it has its default
    pub fn get_setting(&self, field: &str) -> Option<String> {
        let (_, fields) = split_fields(self).ok()?;
        fields
            .iter()
            .find_map(|part| part.split_once(':').filter(|(name, _)| *name == field).map(|(_, value)| value.to_string()))
    }

    /// Names of the node's fields that settings can expose: every field
    /// but its inputs
    pub fn get_setting_names(&self) -> Vec<String> {
        let probe = format!("{}(__no_such_field__: 0)", self.get_name());
        // An amount is a value as often as an input, and a text setting
        // holds a template
        let texts: Vec<&str> = self.get_texts().into_iter().map(|(field, _)| field).collect();
        let inputs: Vec<String> = self
            .get_input_slots()
            .iter()
            .map(|slot| slot.field.to_string())
            .filter(|field| field != "amount" && !texts.contains(&field.as_str()))
            .collect();
        match ron::from_str::<Op>(&probe).map_err(|error| error.code) {
            Err(ron::error::Error::NoSuchStructField { expected, .. }) => expected
                .iter()
                .map(|field| field.to_string())
                // Inputs, and aliases of other fields, are no settings
                .filter(|field| !inputs.contains(field) && field != "factor")
                .collect(),
            _ => vec![],
        }
    }

    /// The node with one field set from RON text
    pub fn apply_setting(&self, field: &str, value: &str) -> Result<Op, String> {
        let (name, mut fields) = split_fields(self)?;
        let set = format!("{field}:{value}");
        match fields.iter().position(|part| part.split_once(':').is_some_and(|(other, _)| other == field)) {
            Some(position) => fields[position] = set,
            None => fields.push(set),
        }
        ron::Options::default()
            .with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME)
            .from_str(&format!("{name}({})", fields.join(",")))
            .map_err(|error| format!("{field}: {}", error.code))
    }
}

/// A pipeline with its groups replaced by their nodes
pub struct Expanded {
    pub pipeline: Pipeline,
    /// Group files read, to watch for changes
    pub files: Vec<PathBuf>,
    /// The shape of each group node, by full name (`group/inner group`)
    pub shapes: HashMap<String, Arc<GroupShape>>,
    /// The node each name reads where that is not the name itself: a
    /// group node's name and `group/output` give the node of that output,
    /// `group/input` the node connected to the input, at every depth
    names: HashMap<String, String>,
}

impl Expanded {
    /// The expanded node a name of the pipeline reads
    pub fn resolve(&self, name: &str) -> String {
        self.names.get(name).cloned().unwrap_or_else(|| name.to_string())
    }
}

/// Group files read during one expansion, and what it found
struct Reader<'a> {
    files: Vec<PathBuf>,
    loaded: HashMap<PathBuf, Arc<GroupFile>>,
    /// Group files as edited, read instead of the files
    overrides: &'a HashMap<PathBuf, GroupFile>,
    problems: Vec<String>,
    /// What names inside groups read: `group/input`, `group` and
    /// `group/output`, at every depth
    names: HashMap<String, String>,
    /// Shapes of group nodes by full name, at every depth
    shapes: HashMap<String, Arc<GroupShape>>,
}

impl Reader<'_> {
    fn read(&mut self, path: &Path) -> Result<Arc<GroupFile>, String> {
        if let Some(group) = self.loaded.get(path) {
            return Ok(Arc::clone(group));
        }
        if !self.files.iter().any(|file| file == path) {
            self.files.push(path.to_path_buf());
        }
        let group = match self.overrides.get(path) {
            Some(group) => Arc::new(group.clone()),
            None => Arc::new(GroupFile::load(path)?),
        };
        self.loaded.insert(path.to_path_buf(), Arc::clone(&group));
        Ok(group)
    }
}

/// One set of nodes being expanded: the pipeline's, or a group's inside a
/// group node
struct Level<'a> {
    nodes: &'a IndexMap<String, Op>,
    /// Directory relative paths start from
    dir: PathBuf,
    /// Prepended to the names of the nodes: empty, or `group node/`
    prefix: String,
    /// What each Input node stands for; empty for the pipeline
    inputs: HashMap<String, String>,
    /// Group files enclosing this level, to catch groups using themselves
    stack: Vec<PathBuf>,
    /// Output nodes of each group node expanded so far
    expanded: HashMap<String, Option<Vec<(String, String)>>>,
}

/// A name split into node and output: `node` or `node/output`
fn split_reference(reference: &str) -> (&str, Option<&str>) {
    match reference.split_once('/') {
        Some((node, output)) => (node, Some(output)),
        None => (reference, None),
    }
}

impl Level<'_> {
    fn get_place(&self) -> String {
        match self.prefix.is_empty() {
            true => "pipeline".to_string(),
            false => format!("group \"{}\"", self.prefix.trim_end_matches('/')),
        }
    }

    /// The expanded node a reference of this level reads; empty when it
    /// reads nothing
    fn resolve(&mut self, reference: &str, reader: &mut Reader, out: &mut IndexMap<String, Op>) -> String {
        if reference.is_empty() {
            return String::new();
        }
        let (node, output) = split_reference(reference);
        let level_nodes = self.nodes;
        match level_nodes.get(node) {
            Some(Op::Input { .. }) if output.is_none() => self.inputs.get(node).cloned().unwrap_or_default(),
            Some(Op::Group { .. }) => {
                let outputs = self.expand_group(node, reader, out).unwrap_or_default();
                let found = match output {
                    None => outputs.first(),
                    Some(output) => outputs.iter().find(|(name, _)| name == output),
                };
                match found {
                    Some((_, resolved)) => resolved.clone(),
                    None => {
                        if let Some(output) = output.filter(|_| !outputs.is_empty()) {
                            let place = self.get_place();
                            reader.problems.push(format!("{place}: group \"{node}\" has no output \"{output}\""));
                        }
                        // Not a node, which the structure check reports
                        format!("{}{reference}", self.prefix)
                    }
                }
            }
            _ => format!("{}{reference}", self.prefix),
        }
    }

    /// Expands a group node once, returning its outputs with the expanded
    /// node each reads; None when it cannot be expanded
    fn expand_group(&mut self, node: &str, reader: &mut Reader, out: &mut IndexMap<String, Op>) -> Option<Vec<(String, String)>> {
        if let Some(outputs) = self.expanded.get(node) {
            return outputs.clone();
        }
        // Marks it under way: a group reading itself stops here
        self.expanded.insert(node.to_string(), None);
        let place = self.get_place();
        let level_nodes = self.nodes;
        let Some(Op::Group { path, inputs, settings, .. }) = level_nodes.get(node) else {
            return None;
        };
        let file = self.dir.join(path);
        if self.stack.contains(&file) {
            reader.problems.push(format!("{place}: group \"{node}\" uses {path}, which uses itself"));
            return None;
        }
        let group = match reader.read(&file) {
            Ok(group) => group,
            Err(problem) => {
                reader.problems.push(format!("{place}: {problem}"));
                return None;
            }
        };
        // The group's nodes with this node's settings
        let mut nodes = group.nodes.clone();
        for (name, value) in settings {
            match group.settings.get(name) {
                None => reader.problems.push(format!("{place}: group \"{node}\" has no setting \"{name}\"")),
                Some((target, field)) => match nodes.get(target).map(|op| op.apply_setting(field, &value.0)) {
                    Some(Ok(op)) => {
                        nodes.insert(target.clone(), op);
                    }
                    Some(Err(problem)) => {
                        reader.problems.push(format!("{place}: group \"{node}\", setting \"{name}\": {problem}"))
                    }
                    None => reader.problems.push(format!("{path}: setting \"{name}\" sets \"{target}\", which is not a node")),
                },
            }
        }
        let mut inner_inputs = HashMap::new();
        for (input, _) in group.get_inputs() {
            let resolved = match inputs.get(input) {
                Some(Num::Node(source) | Num::Linked { node: source, .. }) => self.resolve(source, reader, out),
                // A value given for a number input: a Number node of its own
                Some(Num::Value(value)) => {
                    let name = format!("{}{node}/{input}", self.prefix);
                    out.insert(name.clone(), Op::Number { value: *value });
                    name
                }
                None => String::new(),
            };
            reader.names.insert(format!("{}{node}/{input}", self.prefix), resolved.clone());
            inner_inputs.insert(input.to_string(), resolved);
        }
        for name in inputs.keys().filter(|name| !group.get_inputs().iter().any(|(input, _)| input == name)) {
            reader.problems.push(format!("{place}: group \"{node}\" has no input \"{name}\""));
        }
        let mut stack = self.stack.clone();
        stack.push(file.clone());
        let mut inner = Level {
            nodes: &nodes,
            dir: file.parent().map(Path::to_path_buf).unwrap_or_default(),
            prefix: format!("{}{node}/", self.prefix),
            inputs: inner_inputs,
            stack,
            expanded: HashMap::new(),
        };
        inner.expand_all(reader, out);
        let outputs: Vec<(String, String)> = group
            .outputs
            .iter()
            .map(|output| {
                if !nodes.contains_key(output) {
                    reader.problems.push(format!("{path}: output \"{output}\" is not a node"));
                }
                (output.clone(), inner.resolve(output, reader, out))
            })
            .collect();
        if outputs.is_empty() {
            reader.problems.push(format!("{path}: a group needs at least one output"));
        }
        let get_kind = |name: &str| -> Kind {
            match nodes.get(name) {
                Some(Op::Input { kind }) => *kind,
                _ => out.get(&inner.resolve_quiet(name)).map_or(Kind::Image, Op::get_output_kind),
            }
        };
        let shape = GroupShape {
            inputs: group.get_inputs().iter().map(|(name, kind)| (name.to_string(), *kind)).collect(),
            outputs: group.outputs.iter().map(|output| (output.clone(), get_kind(output))).collect(),
            settings: group
                .settings
                .iter()
                .map(|(name, (target, field))| (name.clone(), target.clone(), field.clone()))
                .collect(),
        };
        let full = format!("{}{node}", self.prefix);
        reader.shapes.insert(full.clone(), Arc::new(shape));
        if let Some((_, first)) = outputs.first() {
            reader.names.insert(full.clone(), first.clone());
        }
        for (output, resolved) in &outputs {
            reader.names.insert(format!("{full}/{output}"), resolved.clone());
        }
        self.expanded.insert(node.to_string(), Some(outputs.clone()));
        Some(outputs)
    }

    /// `resolve` for names already expanded, without reporting anything
    fn resolve_quiet(&self, name: &str) -> String {
        match self.nodes.get(name) {
            Some(Op::Input { .. }) => self.inputs.get(name).cloned().unwrap_or_default(),
            Some(Op::Group { .. }) => self
                .expanded
                .get(name)
                .cloned()
                .flatten()
                .and_then(|outputs| outputs.first().map(|(_, resolved)| resolved.clone()))
                .unwrap_or_default(),
            _ => format!("{}{name}", self.prefix),
        }
    }

    /// Adds every node of the level to `out`, expanding group nodes
    fn expand_all(&mut self, reader: &mut Reader, out: &mut IndexMap<String, Op>) {
        let place = self.get_place();
        let level_nodes = self.nodes;
        for (name, op) in level_nodes {
            if name.contains('/') {
                reader.problems.push(format!("{place}: node \"{name}\": names cannot contain /"));
                continue;
            }
            match op {
                Op::Group { .. } => {
                    self.expand_group(name, reader, out);
                }
                Op::Input { .. } if self.prefix.is_empty() => {
                    reader.problems.push(format!("node \"{name}\": Input nodes belong in group files"));
                }
                Op::Input { .. } => (),
                op => {
                    let mut op = op.clone();
                    let sources: Vec<(String, String)> = op
                        .get_input_slots()
                        .into_iter()
                        .filter_map(|slot| Some((slot.field.to_string(), slot.node?.to_string())))
                        .collect();
                    for (field, source) in sources {
                        let resolved = self.resolve(&source, reader, out);
                        match resolved.is_empty() {
                            true => op.remove_input(&field),
                            false => op.set_input(&field, &resolved),
                        };
                    }
                    // Paths in group files are relative to the group file
                    if !self.prefix.is_empty() {
                        for template in op.get_file_templates_mut() {
                            if !template.starts_with('{') && !Path::new(template.as_str()).is_absolute() {
                                *template = self.dir.join(&*template).to_string_lossy().to_string();
                            }
                        }
                    }
                    out.insert(format!("{}{name}", self.prefix), op);
                }
            }
        }
    }
}

impl Pipeline {
    /// The pipeline with every group node replaced by the nodes of its
    /// group file; group paths are relative to `base_dir`
    pub fn expand_groups(&self, base_dir: &Path) -> Result<Expanded, Vec<String>> {
        self.expand_groups_with(base_dir, &HashMap::new())
    }

    /// `expand_groups`, reading the group files in `overrides`, by
    /// absolute path, as given instead of from disk
    pub fn expand_groups_with(&self, base_dir: &Path, overrides: &HashMap<PathBuf, GroupFile>) -> Result<Expanded, Vec<String>> {
        let mut reader = Reader {
            files: vec![],
            loaded: HashMap::new(),
            overrides,
            problems: vec![],
            names: HashMap::new(),
            shapes: HashMap::new(),
        };
        let mut out = IndexMap::new();
        let mut level = Level {
            nodes: &self.nodes,
            dir: base_dir.to_path_buf(),
            prefix: String::new(),
            inputs: HashMap::new(),
            stack: vec![],
            expanded: HashMap::new(),
        };
        level.expand_all(&mut reader, &mut out);
        let names = std::mem::take(&mut reader.names);
        let mut pipeline = self.clone();
        pipeline.nodes = out;
        pipeline.outputs = self
            .outputs
            .iter()
            .map(|(name, output)| {
                let mut output = output.clone();
                if let Some(path_node) = output.get_path_node()
                    && let Some(resolved) = names.get(path_node)
                {
                    output.set_path_node(&resolved.clone());
                }
                (names.get(name).cloned().unwrap_or_else(|| name.clone()), output)
            })
            .collect();
        if !reader.problems.is_empty() {
            let mut seen = HashSet::new();
            reader.problems.retain(|problem| seen.insert(problem.clone()));
            return Err(reader.problems);
        }
        Ok(Expanded {
            pipeline,
            files: reader.files,
            shapes: reader.shapes,
            names,
        })
    }

    /// Records the shape of each group node, as an expansion found it, so
    /// editors know the group's inputs and outputs; `prefix` is the full
    /// name of the group these nodes are in, empty for the pipeline
    pub fn set_group_shapes(&mut self, shapes: &HashMap<String, Arc<GroupShape>>, prefix: &str) {
        for (name, op) in &mut self.nodes {
            if let Op::Group { shape, .. } = op {
                let full = match prefix.is_empty() {
                    true => name.clone(),
                    false => format!("{prefix}/{name}"),
                };
                *shape = ShapeCache(shapes.get(&full).cloned());
            }
        }
    }
}

/// A setting value as RON, for a group node's settings
pub fn create_setting(text: &str) -> RonText {
    RonText(text.trim().to_string())
}

/// `path` as seen from `dir`, both absolute, with forward slashes
fn get_relative(path: &Path, dir: &Path) -> String {
    let path: Vec<_> = path.components().collect();
    let dir: Vec<_> = dir.components().collect();
    let common = path.iter().zip(&dir).take_while(|(a, b)| a == b).count();
    if common == 0 {
        return path.iter().collect::<PathBuf>().to_string_lossy().replace('\\', "/");
    }
    let parts: Vec<String> = std::iter::repeat_n("..".to_string(), dir.len() - common)
        .chain(path[common..].iter().map(|part| part.as_os_str().to_string_lossy().to_string()))
        .collect();
    parts.join("/")
}

/// The path with `..` steps taken, without reading the disk
fn get_normalized(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::ParentDir if normalized.file_name().is_some() => {
                normalized.pop();
            }
            std::path::Component::CurDir => (),
            component => normalized.push(component),
        }
    }
    normalized
}

/// Rewrites a node's relative paths, read from `from`, to read the same
/// files from `to`; paths starting with a parameter stay as they are
fn rebase_paths(op: &mut Op, from: &Path, to: &Path) {
    let paths = match op {
        Op::Group { path, .. } => vec![path],
        op => op.get_file_templates_mut(),
    };
    for template in paths {
        if template.starts_with('{') || Path::new(template.as_str()).is_absolute() {
            continue;
        }
        *template = get_relative(&get_normalized(&from.join(&*template)), to);
    }
}

/// A free name from `base`, avoiding `taken`
fn create_free_name(base: &str, taken: &HashSet<String>) -> String {
    match taken.contains(base) {
        false => base.to_string(),
        true => (2..)
            .map(|number| format!("{base}_{number}"))
            .find(|name| !taken.contains(name))
            .unwrap_or_default(),
    }
}

impl Pipeline {
    /// Moves `nodes` into a new group saved at `group_file`, putting a
    /// group node named after `name` in their place, and returns that name
    /// with the group. Inputs from other nodes become the group's inputs;
    /// nodes read from outside, or written to files, become its outputs,
    /// otherwise the last node. `base_dir` is the directory of this
    /// pipeline's paths
    pub fn create_group(
        &mut self,
        nodes: &[String],
        name: &str,
        base_dir: &Path,
        group_file: &Path,
    ) -> Result<(String, GroupFile), String> {
        let chosen: Vec<String> = self.nodes.keys().filter(|node| nodes.contains(node)).cloned().collect();
        if chosen.is_empty() {
            return Err("select the nodes to group".to_string());
        }
        let is_chosen = |reference: &str| chosen.iter().any(|node| node == split_reference(reference).0);
        let group_dir = group_file.parent().map(Path::to_path_buf).unwrap_or_default();

        // Inputs: what the chosen nodes read from elsewhere
        let mut taken: HashSet<String> = chosen.iter().cloned().collect();
        let mut inputs: IndexMap<String, (String, Kind)> = IndexMap::new();
        for node in &chosen {
            for slot in self.nodes[node].get_input_slots() {
                if let Some(source) = slot.node.filter(|source| !is_chosen(source))
                    && !inputs.contains_key(source)
                {
                    let input = create_free_name(&source.replace('/', "_"), &taken);
                    taken.insert(input.clone());
                    inputs.insert(source.to_string(), (input, slot.kind));
                }
            }
        }
        // Outputs: what is read from elsewhere, or written to a file
        let mut outputs: Vec<String> = vec![];
        let mut add_output = |reference: &str| -> Result<(), String> {
            let (node, inner) = split_reference(reference);
            if inner.is_some() {
                return Err(format!("\"{reference}\" is read from outside: group \"{node}\" with the nodes that read it"));
            }
            if !outputs.iter().any(|output| output == node) {
                outputs.push(node.to_string());
            }
            Ok(())
        };
        for (other, op) in &self.nodes {
            if is_chosen(other) {
                continue;
            }
            for (source, _) in op.get_inputs() {
                if is_chosen(source) {
                    add_output(source)?;
                }
            }
        }
        for written in self.outputs.keys().filter(|written| is_chosen(written)) {
            add_output(written)?;
        }
        if outputs.is_empty() {
            outputs.push(chosen.last().cloned().unwrap_or_default());
        }
        outputs.sort_by_key(|output| chosen.iter().position(|node| node == output));

        // The group file
        let mut group = GroupFile::default();
        let corner = chosen
            .iter()
            .filter_map(|node| self.layout.get(node))
            .copied()
            .reduce(|(x, y), (other_x, other_y)| (x.min(other_x), y.min(other_y)));
        for (row, (input, kind)) in inputs.values().enumerate() {
            group.nodes.insert(input.clone(), Op::Input { kind: *kind });
            if let Some((x, y)) = corner {
                group.layout.insert(input.clone(), (x - 320, y + row as i32 * 80));
            }
        }
        for node in &chosen {
            let mut op = self.nodes[node].clone();
            let sources: Vec<(String, String)> = op
                .get_input_slots()
                .into_iter()
                .filter_map(|slot| Some((slot.field.to_string(), slot.node?.to_string())))
                .collect();
            for (field, source) in sources {
                if let Some((input, _)) = inputs.get(&source) {
                    op.set_input(&field, input);
                }
            }
            rebase_paths(&mut op, base_dir, &group_dir);
            group.nodes.insert(node.clone(), op);
            if let Some(position) = self.layout.get(node) {
                group.layout.insert(node.clone(), *position);
            }
        }
        group.collapsed = self.collapsed.iter().filter(|node| chosen.contains(node)).cloned().collect();
        group.outputs = outputs.clone();

        // The group node in place of the nodes
        let mut free: HashSet<String> = self.nodes.keys().filter(|node| !chosen.contains(node)).cloned().collect();
        let instance = create_free_name(name, &free);
        free.insert(instance.clone());
        let renamed = |reference: &str| -> String {
            match outputs.first().map(String::as_str) == Some(reference) {
                true => instance.clone(),
                false => format!("{instance}/{reference}"),
            }
        };
        for (other, op) in self.nodes.iter_mut() {
            if chosen.contains(other) {
                continue;
            }
            let sources: Vec<(String, String)> = op
                .get_input_slots()
                .into_iter()
                .filter_map(|slot| Some((slot.field.to_string(), slot.node?.to_string())))
                .filter(|(_, source)| chosen.contains(source))
                .collect();
            for (field, source) in sources {
                op.set_input(&field, &renamed(&source));
            }
        }
        self.outputs = std::mem::take(&mut self.outputs)
            .into_iter()
            .map(|(node, output)| match chosen.contains(&node) {
                true => (renamed(&node), output),
                false => (node, output),
            })
            .collect();
        let position = chosen.iter().find_map(|node| self.layout.get(node)).copied();
        for node in &chosen {
            self.nodes.shift_remove(node);
            self.layout.shift_remove(node);
        }
        self.collapsed.retain(|node| !chosen.contains(node));
        self.nodes.insert(
            instance.clone(),
            Op::Group {
                path: get_relative(group_file, base_dir),
                inputs: inputs
                    .iter()
                    .map(|(source, (input, _))| (input.clone(), Num::Node(source.clone())))
                    .collect(),
                settings: IndexMap::new(),
                shape: ShapeCache::default(),
            },
        );
        if let Some(position) = position {
            self.layout.insert(instance.clone(), position);
        }
        Ok((instance, group))
    }

    /// Replaces group node `node` by copies of its group's nodes, with its
    /// settings, and returns their names; `group_file` is the group's file
    /// and `base_dir` the directory of this pipeline's paths
    pub fn ungroup(&mut self, node: &str, group: &GroupFile, base_dir: &Path, group_file: &Path) -> Result<Vec<String>, String> {
        let Some(Op::Group { inputs, settings, .. }) = self.nodes.get(node).cloned() else {
            return Err(format!("\"{node}\" is not a group node"));
        };
        let group_dir = group_file.parent().map(Path::to_path_buf).unwrap_or_default();
        let mut nodes = group.nodes.clone();
        for (name, value) in &settings {
            let (target, field) = group.settings.get(name).ok_or(format!("the group has no setting \"{name}\""))?;
            let op = nodes.get(target).ok_or(format!("setting \"{name}\" sets \"{target}\", which is not a node"))?;
            let op = op.apply_setting(field, &value.0)?;
            nodes.insert(target.clone(), op);
        }
        // New names for the group's nodes, the group node's own being free
        let mut taken: HashSet<String> = self.nodes.keys().filter(|other| *other != node).cloned().collect();
        let mut renamed: HashMap<String, String> = HashMap::new();
        // Values given for number inputs become Number nodes
        let mut numbers: Vec<(String, f64)> = vec![];
        for (name, op) in &nodes {
            let new = match op {
                Op::Input { .. } => match inputs.get(name) {
                    Some(Num::Node(source) | Num::Linked { node: source, .. }) => source.clone(),
                    Some(Num::Value(value)) => {
                        let new = create_free_name(name, &taken);
                        taken.insert(new.clone());
                        numbers.push((new.clone(), *value));
                        new
                    }
                    None => String::new(),
                },
                _ => {
                    let new = create_free_name(name, &taken);
                    taken.insert(new.clone());
                    new
                }
            };
            renamed.insert(name.clone(), new);
        }
        let rename = |reference: &str| -> String {
            let (inner, output) = split_reference(reference);
            match (renamed.get(inner), output) {
                (Some(new), Some(output)) => format!("{new}/{output}"),
                (Some(new), None) => new.clone(),
                (None, _) => reference.to_string(),
            }
        };
        // What the group node's name and outputs read from now on
        let mut outer: HashMap<String, String> = HashMap::new();
        for (position, output) in group.outputs.iter().enumerate() {
            let new = rename(output);
            if position == 0 {
                outer.insert(node.to_string(), new.clone());
            }
            outer.insert(format!("{node}/{output}"), new);
        }
        for op in self.nodes.values_mut() {
            let sources: Vec<(String, String)> = op
                .get_input_slots()
                .into_iter()
                .filter_map(|slot| Some((slot.field.to_string(), slot.node?.to_string())))
                .filter(|(_, source)| outer.contains_key(source))
                .collect();
            for (field, source) in sources {
                op.set_input(&field, &outer[&source]);
            }
        }
        self.outputs = std::mem::take(&mut self.outputs)
            .into_iter()
            .map(|(name, output)| (outer.get(&name).cloned().unwrap_or(name), output))
            .collect();
        // Placed around the group node
        let center = self.layout.get(node).copied();
        let positions: Vec<(i32, i32)> = group.layout.values().copied().collect();
        let offset = match (center, positions.first()) {
            (Some((x, y)), Some(_)) => {
                let left = positions.iter().map(|(x, _)| *x).min().unwrap_or_default();
                let top = positions.iter().map(|(_, y)| *y).min().unwrap_or_default();
                Some((x - left, y - top))
            }
            _ => None,
        };
        self.nodes.shift_remove(node);
        self.layout.shift_remove(node);
        self.collapsed.retain(|other| other != node);
        let mut added = vec![];
        for (name, value) in numbers {
            self.nodes.insert(name.clone(), Op::Number { value });
            added.push(name);
        }
        for (name, op) in nodes {
            if let Op::Input { .. } = op {
                continue;
            }
            let mut op = op;
            let sources: Vec<(String, String)> = op
                .get_input_slots()
                .into_iter()
                .filter_map(|slot| Some((slot.field.to_string(), slot.node?.to_string())))
                .collect();
            for (field, source) in sources {
                let new = rename(&source);
                match new.is_empty() {
                    true => op.remove_input(&field),
                    false => op.set_input(&field, &new),
                };
            }
            rebase_paths(&mut op, &group_dir, base_dir);
            let new = renamed[&name].clone();
            if let (Some((x, y)), Some((dx, dy))) = (group.layout.get(&name), offset) {
                self.layout.insert(new.clone(), (x + dx, y + dy));
            }
            if group.collapsed.contains(&name) {
                self.collapsed.push(new.clone());
            }
            self.nodes.insert(new.clone(), op);
            added.push(new);
        }
        Ok(added)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(nodes: &str, outputs: &str) -> Pipeline {
        Pipeline::parse(&format!(
            r#"Pipeline(palette: (image: "p.png", ranges: "r.ranges"), nodes: {{ {nodes} }}, outputs: {{ {outputs} }})"#
        ))
        .unwrap()
    }

    /// A directory with group files, removed when dropped
    struct Groups(PathBuf);

    impl Groups {
        fn new(name: &str, files: &[(&str, &str)]) -> Groups {
            let dir = std::env::temp_dir().join(format!("flow-groups-{name}-{}", std::process::id()));
            for (file, text) in files {
                let path = dir.join(file);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, text).unwrap();
            }
            Groups(dir)
        }
    }

    impl Drop for Groups {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    const MOLDING: &str = r#"Group(
        nodes: {
            "base": Input(kind: Image),
            "profile": Gradient(width: 8, height: 4, range: "Gray", from: 0.9, to: 0.2),
            "texture": Load(path: "wood.png"),
            "result": Combine(base: "base", over: "profile"),
            "shadow": StepMask(input: "result", lightness: 0.3),
        },
        outputs: ["result", "shadow", "base"],
        settings: {"width": ("profile", "width"), "falloff": ("profile", "falloff")},
    )"#;

    #[test]
    fn setting_names_leave_out_inputs() {
        let gradient = Op::create("Gradient", "", "", "Gray").unwrap();
        assert!(gradient.get_setting_names().contains(&"falloff".to_string()));
        let darken = Op::create("Darken", "i", "", "").unwrap();
        assert_eq!(darken.get_setting_names(), ["amount"]);
        let combine = Op::create("Combine", "i", "m", "").unwrap();
        assert!(combine.get_setting_names().is_empty());
    }

    #[test]
    fn settings_read_and_write_single_fields() {
        let op = Op::create("Gradient", "", "", "Gray").unwrap();
        assert_eq!(op.get_setting("width").as_deref(), Some("64"));
        assert_eq!(op.get_setting("falloff"), None);
        let changed = op.apply_setting("falloff", "Circle").unwrap().apply_setting("width", "12").unwrap();
        assert_eq!(changed.get_setting("falloff").as_deref(), Some("Circle"));
        assert_eq!(changed.get_setting("width").as_deref(), Some("12"));
        assert!(op.apply_setting("widht", "12").is_err());
        assert!(op.apply_setting("width", "[1]").is_err());
        // A name reads a number node
        assert_eq!(op.apply_setting("width", "\"wide\"").unwrap().get_setting("width").as_deref(), Some("\"wide\""));
        // Strings with commas and brackets stay whole
        let load = Op::Load { path: "a, (b).png".into() };
        assert_eq!(load.get_setting("path").as_deref(), Some(r#""a, (b).png""#));
    }

    #[test]
    fn groups_expand_into_named_copies() {
        let groups = Groups::new("expand", &[("groups/molding.ron", MOLDING)]);
        let pipeline = parse(
            r#""wall": Load(path: "wall.png"),
               "top": Group(path: "groups/molding.ron", inputs: {"base": "wall"}, settings: {"width": 16, "falloff": Circle}),
               "side": Group(path: "groups/molding.ron", inputs: {"base": "top"}),
               "edge": Not(input: "side/shadow"),
               "same": Invert(input: "top/base"),"#,
            r#""top": "out.png""#,
        );
        let expanded = pipeline.expand_groups(&groups.0).unwrap();
        let nodes = &expanded.pipeline.nodes;
        assert!(nodes.contains_key("top/profile") && nodes.contains_key("side/result"));
        assert!(!nodes.contains_key("top") && !nodes.contains_key("top/base"));
        // Inputs read the connected node; a group's name reads its first output
        assert_eq!(nodes["top/result"].get_inputs()[0].0, "wall");
        assert_eq!(nodes["side/result"].get_inputs()[0].0, "top/result");
        assert_eq!(nodes["edge"].get_inputs()[0].0, "side/shadow");
        // An output that is an input passes the connected node through
        assert_eq!(nodes["same"].get_inputs()[0].0, "wall");
        assert_eq!(expanded.resolve("top"), "top/result");
        assert!(expanded.pipeline.outputs.contains_key("top/result"));
        // Settings apply per group node
        assert_eq!(nodes["top/profile"].get_setting("width").as_deref(), Some("16"));
        assert_eq!(nodes["side/profile"].get_setting("width").as_deref(), Some("8"));
        assert_eq!(nodes["top/profile"].get_setting("falloff").as_deref(), Some("Circle"));
        // Paths in the group file are relative to it
        let texture = nodes["top/texture"].get_file_templates()[0].to_string();
        assert_eq!(PathBuf::from(texture), groups.0.join("groups/wood.png"));
        let shape = &expanded.shapes["top"];
        assert_eq!(shape.inputs, vec![("base".to_string(), Kind::Image)]);
        assert_eq!(shape.outputs[1], ("shadow".to_string(), Kind::Mask));
        let structure = expanded.pipeline.check_structure(&[]);
        assert!(structure.is_ok(), "{:?}", structure.err());

        // With shapes, a group node lists its inputs, connected or not
        let mut edited = pipeline.clone();
        edited.set_group_shapes(&expanded.shapes, "");
        assert_eq!(edited.nodes["side"].get_input_slots()[0].field, "base");
        assert_eq!(edited.nodes["side"].get_output_kind(), Kind::Image);
        let mut unconnected = edited.nodes["side"].clone();
        unconnected.remove_input("base");
        assert_eq!(unconnected.get_input_slots().len(), 1);
        assert_eq!(unconnected.get_input_slots()[0].node, None);
    }

    #[test]
    fn groups_nest_but_not_in_themselves() {
        let groups = Groups::new(
            "nest",
            &[
                ("molding.ron", MOLDING),
                (
                    "frame.ron",
                    r#"Group(nodes: {"in": Input(kind: Image), "inner": Group(path: "molding.ron", inputs: {"base": "in"}), "out": Not(input: "inner/shadow")}, outputs: ["inner", "out"])"#,
                ),
                ("loop.ron", r#"Group(nodes: {"again": Group(path: "loop.ron")}, outputs: ["again"])"#),
            ],
        );
        let pipeline = parse(r#""a": Load(path: "a.png"), "f": Group(path: "frame.ron", inputs: {"in": "a"}),"#, r#""f": "o.png""#);
        let expanded = pipeline.expand_groups(&groups.0).unwrap();
        assert_eq!(expanded.resolve("f"), "f/inner/result");
        assert_eq!(expanded.pipeline.nodes["f/out"].get_inputs()[0].0, "f/inner/shadow");
        assert_eq!(expanded.pipeline.nodes["f/inner/result"].get_inputs()[0].0, "a");
        assert_eq!(expanded.files.len(), 2);

        let looping = parse(r#""l": Group(path: "loop.ron"),"#, "");
        let problems = looping.expand_groups(&groups.0).err().unwrap();
        assert!(problems.iter().any(|problem| problem.contains("uses itself")), "{problems:?}");
    }

    #[test]
    fn group_problems_are_reported() {
        let groups = Groups::new("problems", &[("m.ron", MOLDING)]);
        let pipeline = parse(
            r#""g": Group(path: "m.ron", inputs: {"base": "x", "extra": "x"}, settings: {"depth": 3, "width": [1]}),
               "x": Load(path: "x.png"),
               "y": Invert(input: "g/nothing"),
               "i": Input(kind: Mask),
               "n": Group(path: "none.ron"),"#,
            "",
        );
        let problems = pipeline.expand_groups(&groups.0).err().unwrap();
        for expected in ["no input \"extra\"", "no setting \"depth\"", "setting \"width\"", "no output \"nothing\"", "Input nodes belong", "none.ron"] {
            assert!(problems.iter().any(|problem| problem.contains(expected)), "{expected}: {problems:?}");
        }
    }

    #[test]
    fn grouping_and_ungrouping_restore_the_pipeline() {
        let dir = std::env::temp_dir().join("flow-grouping");
        let original = parse(
            r#""wall": Load(path: "wall.png"),
               "tex": Load(path: "tex.png"),
               "profile": Gradient(width: 8, height: 4, range: "Gray", from: 0.9, to: 0.2),
               "result": Combine(base: "wall", over: "profile", mask: "shadow"),
               "shadow": StepMask(input: "tex", lightness: 0.3),
               "edge": Not(input: "shadow"),"#,
            r#""result": "out.png""#,
        );
        let mut pipeline = original.clone();
        let chosen = ["tex", "profile", "result", "shadow"].map(String::from);
        let file = dir.join("groups/molding.ron");
        let (instance, group) = pipeline.create_group(&chosen, "molding", &dir, &file).unwrap();
        assert_eq!(instance, "molding");
        assert_eq!(group.outputs, ["result", "shadow"]);
        assert_eq!(group.get_inputs(), vec![("wall", Kind::Image)]);
        assert_eq!(group.nodes["tex"].get_file_templates(), ["../tex.png"]);
        let Op::Group { path, inputs, .. } = &pipeline.nodes["molding"] else {
            panic!("no group node");
        };
        assert_eq!(path, "groups/molding.ron");
        assert_eq!(inputs["wall"], Num::Node("wall".to_string()));
        assert_eq!(pipeline.nodes["edge"].get_inputs()[0].0, "molding/shadow");
        assert!(pipeline.outputs.contains_key("molding"));
        assert!(!pipeline.nodes.contains_key("profile"));

        pipeline.ungroup("molding", &group, &dir, &file).unwrap();
        assert_eq!(pipeline.nodes, original.nodes);
        assert_eq!(pipeline.outputs, original.outputs);
    }

    #[test]
    fn group_files_read_back_unchanged() {
        let group = GroupFile::parse(MOLDING).unwrap();
        let text = group.create_text().unwrap();
        assert!(text.starts_with("Group("), "{text}");
        assert_eq!(GroupFile::parse(&text).unwrap(), group);
        assert_eq!(group.get_inputs(), vec![("base", Kind::Image)]);
        let pipeline = parse(r#""g": Group(path: "m.ron", settings: {"falloff": Circle, "width": 16}),"#, "");
        let written = pipeline.create_text().unwrap();
        assert!(written.contains(r#"settings: {"falloff": Circle, "width": 16}"#), "{written}");
        assert_eq!(Pipeline::parse(&written).unwrap(), pipeline);
    }

    #[test]
    fn number_inputs_take_values_or_nodes() {
        let groups = Groups::new(
            "numbers",
            &[(
                "strip.ron",
                r#"Group(nodes: {"length": Input(kind: Number), "half": Math(op: Divide, a: "length", b: 2), "strip": Gradient(width: "half", height: 1, range: "Gray", from: 0.9, to: 0.2)}, outputs: ["strip", "half"])"#,
            )],
        );
        let pipeline = parse(
            r#""typed": Group(path: "strip.ron", inputs: {"length": 32}),
               "n": Number(value: 8),
               "wired": Group(path: "strip.ron", inputs: {"length": "n"}),
               "chained": Group(path: "strip.ron", inputs: {"length": "typed/half"}),"#,
            "",
        );
        let expanded = pipeline.expand_groups(&groups.0).unwrap();
        let nodes = &expanded.pipeline.nodes;
        assert_eq!(nodes["typed/length"], Op::Number { value: 32f64 });
        assert_eq!(nodes["typed/half"].get_inputs(), vec![("typed/length", Kind::Number)]);
        assert_eq!(nodes["wired/half"].get_inputs(), vec![("n", Kind::Number)]);
        assert_eq!(nodes["chained/half"].get_inputs(), vec![("typed/half", Kind::Number)]);
        assert_eq!(nodes["typed/strip"].get_inputs(), vec![("typed/half", Kind::Number)]);
        assert_eq!(expanded.shapes["typed"].inputs, vec![("length".to_string(), Kind::Number)]);
        assert!(expanded.pipeline.check_structure(&[]).is_ok());
        let written = pipeline.create_text().unwrap();
        assert!(written.contains(r#"inputs: {"length": 32.0}"#) || written.contains(r#"inputs: {"length": 32}"#), "{written}");
    }
}

