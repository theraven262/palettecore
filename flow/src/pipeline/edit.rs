//! Structural edits of a pipeline, as editors make them

use std::collections::HashSet;

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

use super::format::{Op, Pipeline};

/// Nodes copied out of a pipeline, as they go on the clipboard: their
/// settings, positions and collapsed state, not whether they are written
/// to files
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename = "RecolorNodes")]
pub struct NodeFragment {
    pub nodes: IndexMap<String, Op>,
    #[serde(default, skip_serializing_if = "IndexMap::is_empty")]
    pub layout: IndexMap<String, (i32, i32)>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub collapsed: Vec<String>,
}

impl NodeFragment {
    /// The fragment as clipboard text
    pub fn create_text(&self) -> Result<String, String> {
        let config = ron::ser::PrettyConfig::new()
            .depth_limit(2)
            .compact_arrays(true)
            .struct_names(true)
            .extensions(ron::extensions::Extensions::IMPLICIT_SOME);
        let text = ron::ser::to_string_pretty(self, config).map_err(|error| error.to_string())?;
        Ok(text
            .lines()
            .skip_while(|line| line.starts_with("#!"))
            .collect::<Vec<_>>()
            .join("\n"))
    }

    /// Reads clipboard text; None when it holds no copied nodes
    pub fn parse(text: &str) -> Option<Self> {
        if !text.trim_start().starts_with("RecolorNodes(") {
            return None;
        }
        ron::Options::default()
            .with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME)
            .from_str(text)
            .ok()
    }
}

impl Pipeline {
    /// `base`, or `base` with the lowest free number appended
    pub fn create_unique_name(&self, base: &str) -> String {
        match self.nodes.contains_key(base) {
            false => base.to_string(),
            true => (2..)
                .map(|number| format!("{base}_{number}"))
                .find(|name| !self.nodes.contains_key(name))
                .unwrap_or_default(),
        }
    }

    /// Adds `op` under a free name based on `base` at `position`, returning
    /// the name
    pub fn add_node(&mut self, base: &str, op: Op, position: (i32, i32)) -> String {
        let name = self.create_unique_name(base);
        self.nodes.insert(name.clone(), op);
        self.layout.insert(name.clone(), position);
        name
    }

    /// The nodes named, in pipeline order, with their positions and
    /// collapsed state
    pub fn create_fragment(&self, names: &[String]) -> NodeFragment {
        let chosen = |name: &&String| names.contains(name);
        NodeFragment {
            nodes: self
                .nodes
                .iter()
                .filter(|(name, _)| chosen(name))
                .map(|(name, op)| (name.clone(), op.clone()))
                .collect(),
            layout: self
                .layout
                .iter()
                .filter(|(name, _)| chosen(name))
                .map(|(name, position)| (name.clone(), *position))
                .collect(),
            collapsed: self.collapsed.iter().filter(chosen).cloned().collect(),
        }
    }

    /// Adds copies of the fragment's nodes, moved by `offset`, under names
    /// not yet taken; returns the new names. Inputs read the copies where
    /// the fragment holds their source, otherwise the node of that name in
    /// this pipeline, and are disconnected when there is none
    pub fn paste_fragment(&mut self, fragment: &NodeFragment, offset: (i32, i32)) -> Vec<String> {
        let mut taken: HashSet<String> = self.nodes.keys().cloned().collect();
        let renamed: IndexMap<&str, String> = fragment
            .nodes
            .keys()
            .map(|name| {
                let new = match taken.contains(name) {
                    false => name.clone(),
                    true => (2..)
                        .map(|number| format!("{name}_{number}"))
                        .find(|candidate| !taken.contains(candidate))
                        .unwrap_or_default(),
                };
                taken.insert(new.clone());
                (name.as_str(), new)
            })
            .collect();
        for (name, op) in &fragment.nodes {
            let mut op = op.clone();
            let sources: Vec<(String, Option<String>)> = op
                .get_input_slots()
                .into_iter()
                .filter_map(|slot| Some((slot.field.to_string(), slot.node?.to_string())))
                .map(|(field, source)| match renamed.get(source.as_str()) {
                    Some(copy) => (field, Some(copy.clone())),
                    None if self.nodes.contains_key(&source) => (field, Some(source)),
                    None => (field, None),
                })
                .collect();
            for (field, source) in sources {
                match source {
                    Some(source) => op.set_input(&field, &source),
                    None => op.remove_input(&field),
                };
            }
            let new = renamed[name.as_str()].clone();
            if let Some((x, y)) = fragment.layout.get(name) {
                self.layout.insert(new.clone(), (x + offset.0, y + offset.1));
            }
            if fragment.collapsed.contains(name) {
                self.collapsed.push(new.clone());
            }
            self.nodes.insert(new, op);
        }
        renamed.into_values().collect()
    }

    /// Removes a node with its output and position; inputs reading it are
    /// disconnected
    pub fn remove_node(&mut self, name: &str) {
        self.nodes.shift_remove(name);
        for op in self.nodes.values_mut() {
            let fields: Vec<String> = op
                .get_input_slots()
                .into_iter()
                .filter(|slot| slot.node == Some(name))
                .map(|slot| slot.field.to_string())
                .collect();
            for field in fields {
                op.remove_input(&field);
            }
        }
        self.outputs.shift_remove(name);
        for output in self.outputs.values_mut() {
            if output.get_path_node() == Some(name) {
                output.set_path_node("");
            }
        }
        self.layout.shift_remove(name);
        self.collapsed.retain(|collapsed| collapsed != name);
    }

    pub fn is_collapsed(&self, name: &str) -> bool {
        self.collapsed.iter().any(|collapsed| collapsed == name)
    }

    /// Draws a node collapsed in editors, or in full
    pub fn set_collapsed(&mut self, name: &str, collapsed: bool) {
        self.collapsed.retain(|other| other != name);
        if collapsed && self.nodes.contains_key(name) {
            self.collapsed.push(name.to_string());
        }
    }

    /// Renames a node and every reference to it
    pub fn rename_node(&mut self, old: &str, new: &str) -> Result<(), String> {
        if new.trim().is_empty() {
            return Err("a node needs a name".to_string());
        }
        if new.contains('/') {
            return Err("names cannot contain /, which names the outputs of groups".to_string());
        }
        if new != old && self.nodes.contains_key(new) {
            return Err(format!("\"{new}\" is already a node"));
        }
        let rename = |name: String| match name == old {
            true => new.to_string(),
            false => name,
        };
        self.nodes = std::mem::take(&mut self.nodes)
            .into_iter()
            .map(|(name, mut op)| {
                let fields: Vec<String> = op
                    .get_input_slots()
                    .into_iter()
                    .filter(|slot| slot.node == Some(old))
                    .map(|slot| slot.field.to_string())
                    .collect();
                for field in fields {
                    op.set_input(&field, new);
                }
                (rename(name), op)
            })
            .collect();
        self.outputs = std::mem::take(&mut self.outputs)
            .into_iter()
            .map(|(name, mut output)| {
                if output.get_path_node() == Some(old) {
                    output.set_path_node(new);
                }
                (rename(name), output)
            })
            .collect();
        self.layout = std::mem::take(&mut self.layout)
            .into_iter()
            .map(|(name, position)| (rename(name), position))
            .collect();
        self.collapsed = std::mem::take(&mut self.collapsed).into_iter().map(rename).collect();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::format::{Input, Kind, OP_GROUPS, Output};
    use super::super::number::Num;
    use super::*;

    fn parse(nodes: &str) -> Pipeline {
        Pipeline::parse(&format!(
            r#"Pipeline(palette: (image: "p.png", ranges: "r.ranges"), nodes: {{ {nodes} }}, outputs: {{ "c": "out.png" }}, layout: {{ "a": (1, 2) }})"#
        ))
        .unwrap()
    }

    #[test]
    fn renaming_updates_every_reference() {
        let mut pipeline = parse(
            r#""a": Load(path: "x.png"),
            "m": StepMask(input: "a", lightness: 0.5),
            "c": Combine(base: "a", over: (node: "a", at: (3, 4)), mask: "m"),"#,
        );
        pipeline.rename_node("a", "src").unwrap();
        assert_eq!(pipeline.nodes.keys().collect::<Vec<_>>(), ["src", "m", "c"]);
        assert_eq!(pipeline.layout["src"], (1, 2));
        let Op::Combine { base, over, .. } = &pipeline.nodes["c"] else {
            panic!()
        };
        assert_eq!(base, "src");
        // The placement survives
        assert_eq!(
            over,
            &Input::Placed {
                node: "src".to_string(),
                at: (Num::Value(3), Num::Value(4)),
                wrap: true
            }
        );
        pipeline.rename_node("c", "result").unwrap();
        assert!(pipeline.outputs.contains_key("result"));
        assert!(pipeline.rename_node("m", "result").is_err());
        assert!(pipeline.rename_node("m", " ").is_err());
    }

    #[test]
    fn removing_a_node_disconnects_its_readers() {
        let mut pipeline = parse(
            r#""a": Load(path: "x.png"),
            "m": StepMask(input: "a", lightness: 0.5),
            "c": Combine(base: "a", over: (node: "a", at: (3, 4)), mask: "m"),"#,
        );
        pipeline.remove_node("m");
        pipeline.remove_node("a");
        let slots = pipeline.nodes["c"].get_input_slots();
        assert!(slots.iter().all(|slot| slot.node.is_none()), "{slots:?}");
        // Still a valid structure: only the node itself cannot run
        assert!(pipeline.check_structure(&["c".to_string()]).is_ok());
        assert_eq!(pipeline.check_connections(&["c".to_string()]).len(), 2);
        // Placements survive disconnection
        assert!(pipeline.create_text().unwrap().contains(r#"over: (node: "", at: (3, 4))"#));
    }

    #[test]
    fn text_links_and_output_paths_follow_renames_and_removals() {
        let mut pipeline = Pipeline::parse(
            r#"Pipeline(palette: (image: "p.png", ranges: "r.ranges"), nodes: {
                "name": Text(value: "{input}"),
                "a": Load(path: (node: "name", value: "x.png")),
            }, outputs: { "a": (path: (node: "name")) })"#,
        )
        .unwrap();
        pipeline.rename_node("name", "file").unwrap();
        let Op::Load { path } = &pipeline.nodes["a"] else { panic!() };
        assert_eq!(path.get_node(), Some("file"));
        assert_eq!(pipeline.outputs["a"].get_path_node(), Some("file"));
        pipeline.remove_node("file");
        let Op::Load { path } = &pipeline.nodes["a"] else { panic!() };
        assert_eq!(path.get_active_template(), Some("x.png"));
        assert_eq!(pipeline.outputs["a"], Output::Path(String::new()));
    }

    #[test]
    fn adding_and_removing_nodes() {
        let mut pipeline = parse(r#""a": Load(path: "x.png"), "c": Invert(input: "a"),"#);
        let op = Op::create("Invert", "a", "", "").unwrap();
        assert_eq!(pipeline.add_node("c", op.clone(), (0, 0)), "c_2");
        assert_eq!(pipeline.add_node("c", op, (0, 0)), "c_3");
        pipeline.remove_node("c");
        assert!(!pipeline.outputs.contains_key("c") && !pipeline.nodes.contains_key("c"));
    }

    #[test]
    fn every_node_type_has_consistent_inputs() {
        for name in OP_GROUPS.iter().flat_map(|(_, names)| names.iter()) {
            let mut op = Op::create(name, "i", "m", "Gray").unwrap();
            assert_eq!(op.get_name(), *name);
            for slot in op.get_input_slots() {
                assert!(op.clone().set_input(slot.field, "z"), "{name}.{}", slot.field);
            }
            // Twice: connecting an amount to an image adds its placement
            for _ in 0..2 {
                let fields: Vec<String> = op.get_input_slots().iter().map(|slot| slot.field.to_string()).collect();
                for field in fields {
                    op.set_input(&field, "z");
                }
            }
            assert!(op.get_input_slots().iter().all(|slot| slot.node == Some("z")), "{name}");
            // The listing by field predates numeric and text settings
            let texts: Vec<&str> = op.get_texts().into_iter().map(|(field, _)| field).collect();
            let inputs: Vec<(&str, Kind)> = op
                .get_input_slots()
                .into_iter()
                .filter(|slot| !texts.contains(&slot.field))
                .filter_map(|slot| Some((slot.node?, slot.kind)))
                .filter(|(_, kind)| *kind != Kind::Number || matches!(op, Op::Math { .. } | Op::Round { .. } | Op::Format { .. }))
                .collect();
            let expected: Vec<(&str, Kind)> = op
                .get_inputs_by_field_for_test()
                .into_iter()
                .filter(|(_, kind)| *kind != Kind::Number || matches!(op, Op::Math { .. } | Op::Round { .. } | Op::Format { .. }))
                .collect();
            assert_eq!(inputs, expected, "{name}");
        }
    }

    #[test]
    fn scale_reads_older_and_fractional_factors() {
        use palettecore::color_palette::ScaleFactor;
        let pipeline = parse(
            r#""a": Load(path: "x.png"), "b": ScaleInt(input: "a", factor: 3), "c": Scale(input: "b", x: "2/3", y: 0.5),"#,
        );
        let get = |text: &str| text.parse::<ScaleFactor>().unwrap();
        assert_eq!(
            pipeline.nodes["b"],
            Op::Scale { input: "a".into(), x: Num::Value(get("3")), y: None }
        );
        assert_eq!(
            pipeline.nodes["c"],
            Op::Scale { input: "b".into(), x: Num::Value(get("2/3")), y: Some(Num::Value(get("1/2"))) }
        );
        let text = pipeline.create_text().unwrap();
        assert!(text.contains(r#"Scale(input: "b", x: "2/3", y: "1/2")"#), "{text}");
        assert!(text.contains(r#"Scale(input: "a", x: 3)"#), "{text}");
        assert_eq!(Pipeline::parse(&text).unwrap(), pipeline);
    }

    #[test]
    fn gradient_falloffs() {
        use super::super::format::Falloff;
        for progress in [0f32, 0.25, 0.5, 0.75, 1f32] {
            assert_eq!(Falloff::Linear.apply(progress), progress);
            // Reversed is the circle mirrored
            let mirrored = 1f32 - Falloff::Circle.apply(1f32 - progress);
            assert!((Falloff::CircleReversed.apply(progress) - mirrored).abs() < 1e-6);
        }
        assert_eq!((Falloff::Circle.apply(0f32), Falloff::Circle.apply(1f32)), (0f32, 1f32));
        assert!((Falloff::Circle.apply(0.5) - 0.75f32.sqrt()).abs() < 1e-6);
        let pipeline = parse(
            r#""a": Gradient(width: 4, height: 1, range: "Gray", from: 0, to: 1), "b": Gradient(width: 4, height: 1, range: "Gray", from: 0, to: 1, falloff: Circle),"#,
        );
        let text = pipeline.create_text().unwrap();
        assert!(!text.contains("Linear"), "{text}");
        assert!(text.contains("falloff: Circle"), "{text}");
        assert_eq!(Pipeline::parse(&text).unwrap(), pipeline);
    }

    #[test]
    fn collapsed_nodes_follow_renames_and_removals() {
        let mut pipeline = parse(r#""a": Load(path: "x.png"), "b": Invert(input: "a"), "c": Invert(input: "b"),"#);
        pipeline.set_collapsed("a", true);
        pipeline.set_collapsed("b", true);
        pipeline.set_collapsed("missing", true);
        assert_eq!(pipeline.collapsed, vec!["a", "b"]);
        pipeline.rename_node("a", "source").unwrap();
        pipeline.remove_node("b");
        assert_eq!(pipeline.collapsed, vec!["source"]);
        assert!(pipeline.is_collapsed("source") && !pipeline.is_collapsed("c"));
        let text = pipeline.create_text().unwrap();
        assert!(text.contains(r#"collapsed: ["source"]"#), "{text}");
        assert_eq!(Pipeline::parse(&text).unwrap(), pipeline);
        pipeline.set_collapsed("source", false);
        assert!(!pipeline.create_text().unwrap().contains("collapsed"));
    }

    #[test]
    fn pasted_nodes_keep_their_wires() {
        let mut pipeline = parse(
            r#""a": Load(path: "x.png"), "b": Invert(input: "a"), "c": Combine(base: "b", over: "a"),"#,
        );
        pipeline.set_collapsed("c", true);
        let fragment = pipeline.create_fragment(&["c".to_string(), "b".to_string()]);
        assert_eq!(fragment.nodes.keys().collect::<Vec<_>>(), ["b", "c"]);
        let text = fragment.create_text().unwrap();
        assert!(text.starts_with("RecolorNodes("), "{text}");
        assert_eq!(NodeFragment::parse(&text), Some(fragment.clone()));
        assert_eq!(NodeFragment::parse("just text"), None);

        let added = pipeline.paste_fragment(&fragment, (10, 20));
        assert_eq!(added, ["b_2", "c_2"]);
        // Wires within the copy follow it; the one from outside stays
        let copy = pipeline.create_fragment(&["c_2".to_string()]);
        assert_eq!(
            copy.nodes["c_2"].get_input_slots().iter().map(|slot| slot.node).collect::<Vec<_>>()[..3],
            [Some("b_2"), Some("a"), None]
        );
        assert!(pipeline.is_collapsed("c_2") && !pipeline.is_collapsed("b_2"));
        assert_eq!(pipeline.layout.get("b_2"), None);

        // In a pipeline without "a", its input is disconnected
        let mut other = parse(r#""z": Load(path: "z.png"),"#);
        let added = other.paste_fragment(&pipeline.create_fragment(&["b".to_string()]), (0, 0));
        assert_eq!(added, ["b"]);
        assert_eq!(other.nodes["b"].get_input_slots()[0].node, None);
    }

    #[test]
    fn numbers_override_settings_and_give_them_back() {
        let mut gradient = Op::create("Gradient", "", "", "Gray").unwrap();
        assert!(gradient.get_input_slots().iter().any(|slot| slot.field == "width" && slot.kind == Kind::Number));
        gradient.set_number_input("width", "length");
        assert_eq!(gradient.get_inputs(), vec![("length", Kind::Number)]);
        gradient.remove_input("width");
        assert_eq!(gradient.get_setting("width").as_deref(), Some("64"));

        // Connecting a position places the input
        let mut combine = Op::create("Combine", "a", "", "").unwrap();
        combine.set_number_input("over.at.x", "step");
        let Op::Combine { over: Input::Placed { node, at, wrap }, .. } = &combine else {
            panic!("not placed: {combine:?}");
        };
        assert_eq!((node.as_str(), at.0.clone(), *wrap), ("a", Num::Linked { node: "step".to_string(), value: 0 }, true));

        // An unset pivot comes back unset
        let mut contrast = Op::create("Contrast", "a", "", "").unwrap();
        contrast.set_number_input("pivot", "p");
        contrast.remove_input("pivot");
        assert_eq!(contrast, Op::create("Contrast", "a", "", "").unwrap());

        // An amount takes a number, keeping its constant, or an image
        let mut darken = Op::create("Darken", "a", "", "").unwrap();
        darken.set_number_input("amount", "n");
        assert_eq!(darken.get_inputs()[1], ("n", Kind::Number));
        darken.remove_input("amount");
        assert_eq!(darken, Op::create("Darken", "a", "", "").unwrap());
        darken.set_input("amount", "grime");
        assert_eq!(darken.get_inputs()[1], ("grime", Kind::Image));
    }
}

