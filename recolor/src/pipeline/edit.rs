//! Structural edits of a pipeline, as editors make them

use super::format::{Op, Pipeline};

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

    /// Removes a node with its output and position; inputs reading it are
    /// disconnected
    pub fn remove_node(&mut self, name: &str) {
        self.nodes.shift_remove(name);
        for op in self.nodes.values_mut() {
            let fields: Vec<&'static str> = op
                .get_input_slots()
                .into_iter()
                .filter(|slot| slot.node == Some(name))
                .map(|slot| slot.field)
                .collect();
            for field in fields {
                op.remove_input(field);
            }
        }
        self.outputs.shift_remove(name);
        self.layout.shift_remove(name);
    }

    /// Renames a node and every reference to it
    pub fn rename_node(&mut self, old: &str, new: &str) -> Result<(), String> {
        if new.trim().is_empty() {
            return Err("a node needs a name".to_string());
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
                let fields: Vec<&'static str> = op
                    .get_input_slots()
                    .into_iter()
                    .filter(|slot| slot.node == Some(old))
                    .map(|slot| slot.field)
                    .collect();
                for field in fields {
                    op.set_input(field, new);
                }
                (rename(name), op)
            })
            .collect();
        self.outputs = std::mem::take(&mut self.outputs)
            .into_iter()
            .map(|(name, output)| (rename(name), output))
            .collect();
        self.layout = std::mem::take(&mut self.layout)
            .into_iter()
            .map(|(name, position)| (rename(name), position))
            .collect();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::format::{Input, OP_GROUPS};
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
                at: (3, 4),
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
            let fields: Vec<&str> = op.get_input_slots().iter().map(|slot| slot.field).collect();
            for field in fields {
                op.set_input(field, "z");
            }
            assert!(op.get_input_slots().iter().all(|slot| slot.node == Some("z")), "{name}");
            assert_eq!(op.get_inputs(), op.get_inputs_by_field_for_test(), "{name}");
        }
    }
}
