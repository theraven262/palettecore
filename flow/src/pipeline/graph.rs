//! Structural checks: references, kinds, templates, cycles, evaluation order

use std::collections::{HashMap, HashSet};

use super::format::{Kind, Output, Pipeline};
use super::text::Txt;
use super::template::{get_param_of_key, get_template_keys};

pub struct Structure {
    /// Nodes needed for the outputs and dumps, inputs before their users
    pub order: Vec<String>,
    /// Nodes nothing needs
    pub unused: Vec<String>,
}

#[derive(Clone, Copy, PartialEq)]
enum VisitState {
    Visiting,
    Done,
}

impl Pipeline {
    /// Every template of the pipeline in use, with a description of its
    /// place: paths, and text settings not given by a node
    pub fn get_templates(&self) -> Vec<(String, &str)> {
        let mut templates = vec![
            ("palette image".to_string(), self.palette.image.as_str()),
            ("palette ranges".to_string(), self.palette.ranges.as_str()),
        ];
        for (name, op) in &self.nodes {
            for template in op.get_active_templates() {
                templates.push((format!("node \"{name}\""), template));
            }
        }
        for (node, output) in &self.outputs {
            if let Some(template) = output.get_active_template() {
                templates.push((format!("output of \"{node}\""), template));
            }
        }
        templates
    }

    /// Nodes to evaluate for the outputs: the outputs, and the text nodes
    /// giving their paths
    pub fn get_output_roots(&self) -> Vec<&str> {
        let mut roots: Vec<&str> = self.outputs.keys().map(String::as_str).collect();
        roots.extend(self.outputs.values().filter_map(Output::get_path_node));
        roots
    }

    /// Every template the text in `text` may come from: its own, or those
    /// of the text nodes it reads, all the way up
    pub fn get_text_sources<'a>(&'a self, text: &'a Txt) -> Vec<&'a str> {
        let mut templates = vec![];
        let mut pending: Vec<&str> = match text.get_node() {
            Some(node) => vec![node],
            None => return vec![text.get_template()],
        };
        let mut seen = HashSet::new();
        while let Some(node) = pending.pop() {
            let Some(op) = self.nodes.get(node).filter(|_| seen.insert(node)) else {
                continue;
            };
            templates.extend(op.get_active_templates());
            pending.extend(
                op.get_input_slots()
                    .into_iter()
                    .filter(|slot| slot.kind == Kind::Text)
                    .filter_map(|slot| slot.node),
            );
        }
        templates
    }

    /// For each output, every template its path may come from
    pub fn get_output_path_sources(&self) -> Vec<Vec<&str>> {
        self.outputs
            .values()
            .map(|output| match output {
                Output::Path(path) => vec![path.as_str()],
                Output::Detailed { path, .. } => self.get_text_sources(path),
            })
            .collect()
    }

    /// Checks the pipeline's structure; `extra_roots` are nodes to evaluate
    /// besides the outputs (dumps)
    pub fn check_structure(&self, extra_roots: &[String]) -> Result<Structure, Vec<String>> {
        let mut problems = vec![];
        for (name, op) in &self.nodes {
            for (input, kind) in op.get_inputs() {
                match self.nodes.get(input) {
                    None => problems.push(format!("node \"{name}\": \"{input}\" is not a node")),
                    Some(source) if source.get_output_kind() != kind => problems.push(format!(
                        "node \"{name}\": \"{input}\" is {}, {kind} is needed here",
                        source.get_output_kind()
                    )),
                    Some(_) => (),
                }
            }
        }
        for node in self.outputs.keys().chain(extra_roots) {
            if !self.nodes.contains_key(node) {
                problems.push(format!("output \"{node}\" is not a node"));
            }
        }
        for (node, output) in &self.outputs {
            if let Some(path_node) = output.get_path_node() {
                match self.nodes.get(path_node) {
                    None => problems.push(format!("output of \"{node}\": \"{path_node}\" is not a node")),
                    Some(source) if source.get_output_kind() != Kind::Text => problems.push(format!(
                        "output of \"{node}\": \"{path_node}\" is {}, a text is needed for the path",
                        source.get_output_kind()
                    )),
                    Some(_) => (),
                }
            }
        }
        for (place, template) in self.get_templates() {
            match get_template_keys(template) {
                Ok(keys) => keys
                    .iter()
                    .filter(|key| get_param_of_key(key, |param| self.params.contains_key(param)).is_none())
                    .for_each(|key| {
                        problems.push(format!("{place}: {{{key}}} is not a declared parameter"))
                    }),
                Err(problem) => problems.push(format!("{place}: {problem}")),
            }
        }
        if !problems.is_empty() {
            return Err(problems);
        }

        let mut states: HashMap<&str, VisitState> = HashMap::new();
        let mut order = vec![];
        for root in self.get_output_roots().into_iter().chain(extra_roots.iter().map(String::as_str)) {
            self.visit(root, &mut states, &mut order, &mut vec![])
                .map_err(|cycle| vec![format!("nodes form a cycle: {}", cycle.join(" -> "))])?;
        }
        let unused = self
            .nodes
            .keys()
            .filter(|name| !states.contains_key(name.as_str()))
            .cloned()
            .collect();
        Ok(Structure { order, unused })
    }

    /// Required inputs that are not connected, for nodes in `nodes`
    pub fn check_connections(&self, nodes: &[String]) -> Vec<String> {
        nodes
            .iter()
            .filter_map(|name| self.nodes.get(name).map(|op| (name, op)))
            .flat_map(|(name, op)| {
                op.get_input_slots()
                    .into_iter()
                    .filter(|slot| !slot.optional && slot.node.is_none())
                    .map(move |slot| format!("node \"{name}\": input \"{}\" is not connected", slot.field))
            })
            .collect()
    }

    fn visit<'a>(
        &'a self,
        name: &'a str,
        states: &mut HashMap<&'a str, VisitState>,
        order: &mut Vec<String>,
        path: &mut Vec<&'a str>,
    ) -> Result<(), Vec<String>> {
        path.push(name);
        match states.get(name) {
            Some(VisitState::Done) => (),
            Some(VisitState::Visiting) => {
                let start = path.iter().position(|node| *node == name).unwrap_or(0);
                return Err(path[start..].iter().map(|node| node.to_string()).collect());
            }
            None => {
                states.insert(name, VisitState::Visiting);
                for (input, _) in self.nodes[name].get_inputs() {
                    self.visit(input, states, order, path)?;
                }
                states.insert(name, VisitState::Done);
                order.push(name.to_string());
            }
        }
        path.pop();
        Ok(())
    }
}
