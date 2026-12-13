//! The node graph: boxes with thumbnails and ports, wires between them.
//! Drawing is driven by the pipeline; user actions come back as
//! `GraphAction`s for the app to apply as undoable edits

use std::collections::HashMap;

use eframe::egui::{
    self, Color32, CornerRadius, FontId, Pos2, Rangef, Rect, Sense, Stroke, StrokeKind,
    TextureId, Vec2, containers::DragPanButtons, emath::TSTransform, epaint::CubicBezierShape,
};
use indexmap::IndexMap;
use pal_flow::pipeline::{Kind, OP_GROUPS, Op, Pipeline};

const NODE_WIDTH: f32 = 260f32;
/// Collapsed nodes: the header and a row per input, without the result
const COLLAPSED_WIDTH: f32 = 190f32;
/// Room for the collapse triangle at the left of the header
const TOGGLE_WIDTH: f32 = 16f32;
const HEADER_HEIGHT: f32 = 24f32;
const ROW_HEIGHT: f32 = 20f32;
const PADDING: f32 = 6f32;
const THUMBNAIL_SIZE: f32 = 128f32;
const PORT_RADIUS: f32 = 5f32;
/// How close to a port a dragged wire must be dropped
const PORT_SNAP: f32 = 14f32;
/// Spacing of automatically placed nodes
const COLUMN_WIDTH: f32 = 320f32;
const ROW_SPACING: f32 = 190f32;

const IMAGE_COLOR: Color32 = Color32::from_rgb(90, 170, 200);
const MASK_COLOR: Color32 = Color32::from_rgb(210, 110, 200);
const ERROR_COLOR: Color32 = Color32::from_rgb(230, 90, 90);
const NUMBER_COLOR: Color32 = Color32::from_rgb(220, 190, 80);
const TEXT_COLOR: Color32 = Color32::from_rgb(120, 200, 140);
const OUTPUT_COLOR: Color32 = Color32::from_rgb(120, 200, 120);

pub enum GraphAction {
    /// Select the node alone
    Select(String),
    /// Add the node to the selection, or take it out
    ToggleSelect(String),
    /// Add the nodes to the selection
    SelectBox(Vec<String>),
    ClearSelection,
    /// Show the node in the preview
    Open(String),
    /// New positions of nodes moved together
    Move(Vec<(String, (i32, i32))>),
    /// `kind` is what the source gives
    Connect { node: String, field: String, source: String, kind: Kind },
    Disconnect { node: String, field: String },
    Add { type_name: &'static str, position: (i32, i32) },
    Duplicate(String),
    Delete(String),
    /// Show and edit the nodes of a group node
    Enter(String),
    Ungroup(String),
    ToggleOutput(String),
    /// Keep showing the node in the previews while others are selected
    TogglePin(String),
    /// Draw the node with or without its result
    ToggleCollapse(String),
}

/// Nodes the graph marks
#[derive(Clone, Copy)]
pub struct Marked<'a> {
    /// The node the inspector shows
    pub selected: Option<&'a str>,
    /// Every selected node, the one above included
    pub selection: &'a [String],
    pub pinned: Option<&'a str>,
    /// The graph shows a group: outputs are the group's, not files
    pub in_group: bool,
}

/// What the graph shows about a node besides its settings
pub enum NodeState {
    Ready { texture: TextureId, width: usize, height: usize },
    /// A number node's value, as text
    Number(String),
    Failed(String),
    /// No result yet, perhaps with a reason that is not an error
    Waiting(Option<String>),
}

/// A wire being dragged out of a port
#[derive(Clone)]
enum WireDrag {
    FromInput { node: String, field: String, kind: Kind, alternative: Option<Kind> },
    /// From one output port: the node's name, or `group/output`
    FromOutput { reference: String, kind: Kind },
}

/// Graph view state kept between frames
pub struct GraphState {
    /// The visible part of the graph; zero fits the whole graph
    scene_rect: Rect,
    wire: Option<WireDrag>,
    /// Pointer position in graph coordinates, from the last frame
    pointer: Option<Pos2>,
    /// Where the add-node menu was opened
    menu_position: Option<Pos2>,
    /// Corner of the selection box being dragged, in graph coordinates
    box_start: Option<Pos2>,
    /// The pointer is over the graph
    hovered: bool,
}

impl Default for GraphState {
    fn default() -> Self {
        GraphState {
            scene_rect: Rect::ZERO,
            wire: None,
            pointer: None,
            menu_position: None,
            box_start: None,
            hovered: false,
        }
    }
}

impl GraphState {
    /// Fits the whole graph into view on the next frame
    pub fn fit(&mut self) {
        self.scene_rect = Rect::ZERO;
    }

    /// The pointer in graph coordinates, while it is over the graph
    pub fn get_pointer(&self) -> Option<(i32, i32)> {
        self.pointer
            .filter(|_| self.hovered)
            .map(|pointer| (pointer.x.round() as i32, pointer.y.round() as i32))
    }
}

struct OutputPort {
    /// What an input connected to it reads: the node, or `group/output`
    reference: String,
    /// The output's name for groups, empty otherwise
    label: String,
    kind: Kind,
    position: Pos2,
}

struct Ports {
    /// Field, kind, whether optional, position, and another kind it takes
    inputs: Vec<(String, Kind, bool, Pos2, Option<Kind>)>,
    outputs: Vec<OutputPort>,
}

/// A node's outputs: a group's, by their names, or the node's own
fn get_outputs(op: &Op, node: &str) -> Vec<(String, String, Kind)> {
    match op {
        Op::Group { shape, .. } if shape.0.as_ref().is_some_and(|shape| !shape.outputs.is_empty()) => shape
            .0
            .as_ref()
            .map(|shape| {
                shape
                    .outputs
                    .iter()
                    .enumerate()
                    .map(|(position, (output, kind))| {
                        let reference = match position {
                            0 => node.to_string(),
                            _ => format!("{node}/{output}"),
                        };
                        (reference, output.clone(), *kind)
                    })
                    .collect()
            })
            .unwrap_or_default(),
        op => vec![(node.to_string(), String::new(), op.get_output_kind())],
    }
}

/// The output port a reference reads
fn find_output<'a>(ports: &'a HashMap<&str, Ports>, reference: &str) -> Option<&'a OutputPort> {
    let (node, output) = match reference.split_once('/') {
        Some((node, output)) => (node, Some(output)),
        None => (reference, None),
    };
    let outputs = &ports.get(node)?.outputs;
    match output {
        None => outputs.first(),
        Some(output) => outputs.iter().find(|port| port.label == output),
    }
}

/// Rows of ports a node has: its inputs, or a group's outputs
fn get_row_count(pipeline: &Pipeline, node: &str) -> usize {
    let op = &pipeline.nodes[node];
    op.get_input_slots().len().max(get_outputs(op, node).len())
}

/// Positions of all nodes: stored ones, and columns by depth for the rest
fn get_positions(pipeline: &Pipeline) -> IndexMap<String, Pos2> {
    let mut depths: HashMap<&str, usize> = HashMap::new();
    fn get_depth<'a>(
        pipeline: &'a Pipeline,
        node: &'a str,
        depths: &mut HashMap<&'a str, usize>,
        visiting: &mut Vec<&'a str>,
    ) -> usize {
        if let Some(depth) = depths.get(node) {
            return *depth;
        }
        // Cycles and missing nodes are drawn, not followed
        let Some(op) = pipeline.nodes.get(node).filter(|_| !visiting.contains(&node)) else {
            return 0;
        };
        visiting.push(node);
        let depth = op
            .get_inputs()
            .iter()
            .map(|(input, _)| get_depth(pipeline, input, depths, visiting) + 1)
            .max()
            .unwrap_or(0);
        visiting.pop();
        depths.insert(node, depth);
        depth
    }
    let mut rows: HashMap<usize, usize> = HashMap::new();
    pipeline
        .nodes
        .keys()
        .map(|node| {
            let depth = get_depth(pipeline, node, &mut depths, &mut vec![]);
            let row = rows.entry(depth).or_default();
            let automatic = Pos2::new(depth as f32 * COLUMN_WIDTH, *row as f32 * ROW_SPACING);
            *row += 1;
            let position = pipeline
                .layout
                .get(node)
                .map(|(x, y)| Pos2::new(*x as f32, *y as f32))
                .unwrap_or(automatic);
            (node.clone(), position)
        })
        .collect()
}

fn get_kind_color(kind: Kind) -> Color32 {
    match kind {
        Kind::Image => IMAGE_COLOR,
        Kind::Mask => MASK_COLOR,
        Kind::Number => NUMBER_COLOR,
        Kind::Text => TEXT_COLOR,
    }
}

/// Number and text nodes are small: their ports and their value
fn is_value(pipeline: &Pipeline, node: &str) -> bool {
    matches!(pipeline.nodes[node].get_output_kind(), Kind::Number | Kind::Text) && !matches!(pipeline.nodes[node], Op::Group { .. })
}

/// Groups put their result under the port rows, so output names fit
fn is_stacked(pipeline: &Pipeline, node: &str) -> bool {
    matches!(pipeline.nodes[node], Op::Group { .. })
}

fn get_node_rect(pipeline: &Pipeline, node: &str, position: Pos2) -> Rect {
    let slots = get_row_count(pipeline, node) as f32;
    let rows = slots * ROW_HEIGHT + 2f32 * PADDING;
    let (width, body) = match (pipeline.is_collapsed(node), is_stacked(pipeline, node)) {
        // At least one row, for the output port
        (true, _) => (COLLAPSED_WIDTH, rows.max(ROW_HEIGHT + 2f32 * PADDING)),
        // Ports, then the value
        _ if is_value(pipeline, node) => (COLLAPSED_WIDTH, rows.max(ROW_HEIGHT + 2f32 * PADDING) + ROW_HEIGHT),
        (false, true) => (NODE_WIDTH, rows + THUMBNAIL_SIZE + PADDING),
        (false, false) => (NODE_WIDTH, (THUMBNAIL_SIZE + 2f32 * PADDING).max(rows)),
    };
    Rect::from_min_size(position, Vec2::new(width, HEADER_HEIGHT + body))
}

fn get_ports(pipeline: &Pipeline, node: &str, rect: Rect) -> Ports {
    let first_row = rect.min.y + HEADER_HEIGHT + PADDING + ROW_HEIGHT / 2f32;
    Ports {
        inputs: pipeline.nodes[node]
            .get_input_slots()
            .iter()
            .enumerate()
            .map(|(row, slot)| {
                let position = Pos2::new(rect.min.x, first_row + row as f32 * ROW_HEIGHT);
                (slot.field.to_string(), slot.kind, slot.optional, position, slot.alternative)
            })
            .collect(),
        outputs: get_outputs(&pipeline.nodes[node], node)
            .into_iter()
            .enumerate()
            .map(|(row, (reference, label, kind))| OutputPort {
                reference,
                label,
                kind,
                position: Pos2::new(rect.max.x, first_row + row as f32 * ROW_HEIGHT),
            })
            .collect(),
    }
}

fn paint_wire(painter: &egui::Painter, from: Pos2, to: Pos2, color: Color32) {
    let bend = ((to.x - from.x).abs() / 2f32).max(40f32);
    painter.add(CubicBezierShape::from_points_stroke(
        [from, from + Vec2::new(bend, 0f32), to - Vec2::new(bend, 0f32), to],
        false,
        Color32::TRANSPARENT,
        Stroke::new(2f32, color),
    ));
}

/// Draws the graph and returns what the user did
pub fn show_graph(
    ui: &mut egui::Ui,
    state: &mut GraphState,
    pipeline: &Pipeline,
    nodes: &HashMap<String, NodeState>,
    marked: Marked,
) -> Vec<GraphAction> {
    let mut actions = vec![];
    let positions = get_positions(pipeline);
    let rects: IndexMap<&str, Rect> = positions
        .iter()
        .map(|(node, position)| (node.as_str(), get_node_rect(pipeline, node, *position)))
        .collect();
    let ports: HashMap<&str, Ports> = rects
        .iter()
        .map(|(node, rect)| (*node, get_ports(pipeline, node, *rect)))
        .collect();

    // Shift+drag on the background draws a selection box instead of panning
    let modifiers = ui.input(|input| input.modifiers);
    let pan_buttons = match modifiers.shift || state.box_start.is_some() {
        true => DragPanButtons::MIDDLE,
        false => DragPanButtons::PRIMARY | DragPanButtons::MIDDLE,
    };
    let scene = egui::Scene::new()
        .zoom_range(Rangef::new(0.1, 2f32))
        // The secondary button opens menus instead of panning
        .drag_pan_buttons(pan_buttons);
    let mut scene_rect = state.scene_rect;
    let response = scene
        .show(ui, &mut scene_rect, |ui| {
            let to_scene = ui
                .ctx()
                .layer_transform_from_global(ui.layer_id())
                .unwrap_or(TSTransform::IDENTITY);
            state.pointer = ui.ctx().pointer_latest_pos().map(|pointer| to_scene * pointer);
            let painter = ui.painter().clone();

            // Wires first, so nodes cover them
            for (node, op) in &pipeline.nodes {
                for (slot, (_, kind, _, to, _)) in op.get_input_slots().iter().zip(&ports[node.as_str()].inputs) {
                    if let Some(source) = slot.node.and_then(|source| find_output(&ports, source)) {
                        paint_wire(&painter, source.position, *to, get_kind_color(*kind));
                    }
                }
            }

            // An empty graph still has an area to fit
            ui.expand_to_include_rect(Rect::from_min_size(Pos2::ZERO, Vec2::new(600f32, 400f32)));
            if rects.is_empty() {
                painter.text(
                    Pos2::new(300f32, 200f32),
                    egui::Align2::CENTER_CENTER,
                    "Right-click to add a node",
                    FontId::proportional(18f32),
                    ui.visuals().weak_text_color(),
                );
            }
            for (node, rect) in &rects {
                // Lets fitting find the graph's bounds
                ui.expand_to_include_rect(rect.expand(20f32));
                show_node(ui, &painter, pipeline, node, &rects, &ports[node], nodes.get(*node), marked, state, &mut actions);
            }
            if let (Some(start), Some(pointer)) = (state.box_start, state.pointer) {
                let selection = ui.visuals().selection;
                painter.rect(
                    Rect::from_two_pos(start, pointer),
                    0f32,
                    selection.bg_fill.gamma_multiply(0.25),
                    Stroke::new(1f32, selection.stroke.color),
                    StrokeKind::Inside,
                );
            }

            // The wire being dragged follows the pointer
            if let (Some(wire), Some(pointer)) = (&state.wire, state.pointer) {
                match wire {
                    WireDrag::FromInput { node, field, kind, .. } => {
                        if let Some((_, _, _, port, _)) = ports[node.as_str()].inputs.iter().find(|input| input.0 == *field) {
                            paint_wire(&painter, pointer, *port, get_kind_color(*kind));
                        }
                    }
                    WireDrag::FromOutput { reference, kind } => {
                        if let Some(port) = find_output(&ports, reference) {
                            paint_wire(&painter, port.position, pointer, get_kind_color(*kind));
                        }
                    }
                }
                if ui.input(|input| input.pointer.any_released()) {
                    if let Some(action) = drop_wire(wire, pointer, pipeline, &ports) {
                        actions.push(action);
                    }
                    state.wire = None;
                }
            }
        })
        .response;
    state.scene_rect = scene_rect;
    state.hovered = response.contains_pointer();

    // Only on the background, never on a node
    let on_node = state.pointer.is_some_and(|pointer| rects.values().any(|rect| rect.contains(pointer)));
    if response.drag_started_by(egui::PointerButton::Primary) && modifiers.shift && !on_node {
        state.box_start = state.pointer;
    }
    if let Some(start) = state.box_start
        && !ui.input(|input| input.pointer.primary_down())
    {
        let area = Rect::from_two_pos(start, state.pointer.unwrap_or(start));
        let inside: Vec<String> = rects
            .iter()
            .filter(|(_, rect)| rect.intersects(area))
            .map(|(node, _)| node.to_string())
            .collect();
        actions.push(GraphAction::SelectBox(inside));
        state.box_start = None;
    }
    if response.clicked() && !modifiers.shift && !modifiers.command && !on_node {
        actions.push(GraphAction::ClearSelection);
    }

    if response.secondary_clicked() {
        state.menu_position = state.pointer;
    }
    response.context_menu(|ui| {
        let position = state.menu_position.unwrap_or_default();
        let position = (position.x.round() as i32, position.y.round() as i32);
        ui.label("Add a node");
        for (group, type_names) in OP_GROUPS {
            ui.menu_button(*group, |ui| {
                for type_name in *type_names {
                    if ui.button(*type_name).clicked() {
                        actions.push(GraphAction::Add {
                            type_name,
                            position,
                        });
                        ui.close();
                    }
                }
            });
        }
    });
    actions
}

/// Connects a dropped wire to the nearest fitting port, or disconnects an
/// input dropped on nothing
fn drop_wire(wire: &WireDrag, pointer: Pos2, pipeline: &Pipeline, ports: &HashMap<&str, Ports>) -> Option<GraphAction> {
    let is_near = |port: Pos2| port.distance(pointer) <= PORT_SNAP;
    match wire {
        WireDrag::FromInput { node, field, kind, alternative } => {
            let _ = pipeline;
            let source = ports
                .iter()
                .filter(|(source, _)| *source != node)
                .flat_map(|(_, ports)| &ports.outputs)
                .find(|port| (port.kind == *kind || Some(port.kind) == *alternative) && is_near(port.position))
                .map(|port| (port.reference.clone(), port.kind));
            Some(match source {
                Some((source, kind)) => GraphAction::Connect {
                    node: node.clone(),
                    field: field.clone(),
                    source,
                    kind,
                },
                None => GraphAction::Disconnect { node: node.clone(), field: field.clone() },
            })
        }
        WireDrag::FromOutput { reference: source, kind } => ports
            .iter()
            .filter(|(target, _)| **target != source.split('/').next().unwrap_or_default())
            .find_map(|(target, ports)| {
                ports
                    .inputs
                    .iter()
                    .find(|(_, input_kind, _, port, alternative)| {
                        (input_kind == kind || alternative.as_ref() == Some(kind)) && is_near(*port)
                    })
                    .map(|(field, ..)| GraphAction::Connect {
                        node: target.to_string(),
                        field: field.clone(),
                        source: source.clone(),
                        kind: *kind,
                    })
            }),
    }
}

#[allow(clippy::too_many_arguments)]
fn show_node(
    ui: &mut egui::Ui,
    painter: &egui::Painter,
    pipeline: &Pipeline,
    node: &str,
    rects: &IndexMap<&str, Rect>,
    ports: &Ports,
    node_state: Option<&NodeState>,
    marked: Marked,
    state: &mut GraphState,
    actions: &mut Vec<GraphAction>,
) {
    let op = &pipeline.nodes[node];
    let rect = rects[node];
    let visuals = ui.visuals().clone();
    let id = ui.scope_id().with(("node", node));

    let response = ui.interact(rect, id, Sense::click_and_drag());
    let in_selection = marked.selection.iter().any(|selected| selected == node);
    let modifiers = ui.input(|input| input.modifiers);
    if response.clicked() {
        actions.push(match modifiers.shift || modifiers.command {
            true => GraphAction::ToggleSelect(node.to_string()),
            false => GraphAction::Select(node.to_string()),
        });
    }
    // Dragging a node outside the selection drags it alone
    if response.drag_started() && !in_selection {
        actions.push(GraphAction::Select(node.to_string()));
    }
    let is_group = matches!(op, Op::Group { .. });
    if response.double_clicked() {
        actions.push(match is_group {
            true => GraphAction::Enter(node.to_string()),
            false => GraphAction::Open(node.to_string()),
        });
    }
    if response.dragged() {
        let delta = response.drag_delta();
        let moved: Vec<&str> = match in_selection {
            true => marked.selection.iter().map(String::as_str).collect(),
            false => vec![node],
        };
        let moves = moved
            .into_iter()
            .filter_map(|moved| {
                let position = rects.get(moved)?.min + delta;
                Some((moved.to_string(), (position.x.round() as i32, position.y.round() as i32)))
            })
            .collect();
        actions.push(GraphAction::Move(moves));
    }
    let is_output = pipeline.outputs.contains_key(node);
    let pinned = marked.pinned == Some(node);
    let collapsed = pipeline.is_collapsed(node);
    response.context_menu(|ui| {
        let collapse_label = match collapsed {
            true => "Expand",
            false => "Collapse",
        };
        if ui.button(collapse_label).on_hover_text("show or hide the result (C)").clicked() {
            actions.push(GraphAction::ToggleCollapse(node.to_string()));
            ui.close();
        }
        if ui.button("Preview").clicked() {
            actions.push(GraphAction::Open(node.to_string()));
            ui.close();
        }
        let pin_label = match pinned {
            true => "Unpin preview",
            false => "Pin preview",
        };
        if ui.button(pin_label).on_hover_text("keep showing this node in the previews while editing others (P)").clicked() {
            actions.push(GraphAction::TogglePin(node.to_string()));
            ui.close();
        }
        let output_label = match is_output {
            true => "Stop writing to a file",
            false => "Write to a file",
        };
        if ui.button(output_label).clicked() {
            actions.push(GraphAction::ToggleOutput(node.to_string()));
            ui.close();
        }
        if is_group {
            if ui.button("Enter group").on_hover_text("show and edit its nodes (double-click)").clicked() {
                actions.push(GraphAction::Enter(node.to_string()));
                ui.close();
            }
            if ui.button("Ungroup").on_hover_text("put copies of its nodes in its place").clicked() {
                actions.push(GraphAction::Ungroup(node.to_string()));
                ui.close();
            }
        }
        if ui.button("Duplicate").clicked() {
            actions.push(GraphAction::Duplicate(node.to_string()));
            ui.close();
        }
        if ui.button("Delete").clicked() {
            actions.push(GraphAction::Delete(node.to_string()));
            ui.close();
        }
    });

    // Box
    let stroke = match (in_selection, node_state) {
        (true, _) if marked.selected == Some(node) => Stroke::new(2.5, visuals.selection.stroke.color),
        (true, _) => Stroke::new(1.5, visuals.selection.stroke.color),
        (false, Some(NodeState::Failed(_))) => Stroke::new(1.5, ERROR_COLOR),
        _ => visuals.widgets.noninteractive.bg_stroke,
    };
    let radius = CornerRadius::same(6);
    painter.rect(rect, radius, visuals.window_fill, stroke, StrokeKind::Inside);
    let header = Rect::from_min_size(rect.min, Vec2::new(rect.width(), HEADER_HEIGHT));
    painter.rect_filled(
        header.shrink(1f32),
        CornerRadius { nw: 5, ne: 5, sw: 0, se: 0 },
        visuals.faint_bg_color,
    );
    // The triangle that collapses and expands
    let toggle = Rect::from_min_size(header.min, Vec2::new(TOGGLE_WIDTH + PADDING, HEADER_HEIGHT));
    painter.text(
        toggle.center(),
        egui::Align2::CENTER_CENTER,
        match collapsed {
            true => "▸",
            false => "▾",
        },
        FontId::proportional(13f32),
        visuals.weak_text_color(),
    );
    painter.text(
        header.left_center() + Vec2::new(PADDING + TOGGLE_WIDTH, 0f32),
        egui::Align2::LEFT_CENTER,
        node,
        FontId::proportional(13f32),
        visuals.strong_text_color(),
    );
    painter.text(
        header.right_center() - Vec2::new(PADDING, 0f32),
        egui::Align2::RIGHT_CENTER,
        op.get_name(),
        FontId::proportional(11f32),
        visuals.weak_text_color(),
    );

    // Result, unless collapsed
    // Under the port rows for groups, beside them otherwise
    let thumbnail_top = match is_stacked(pipeline, node) {
        true => rect.min.y + HEADER_HEIGHT + PADDING + get_row_count(pipeline, node) as f32 * ROW_HEIGHT,
        false => rect.min.y + HEADER_HEIGHT + PADDING,
    };
    let thumbnail = Rect::from_min_size(
        Pos2::new(rect.max.x - PADDING - THUMBNAIL_SIZE, thumbnail_top),
        Vec2::splat(THUMBNAIL_SIZE),
    );
    match node_state.filter(|_| !collapsed) {
        Some(NodeState::Number(value)) => {
            // A long text shows its end, which for paths is the file name
            painter.with_clip_rect(rect.shrink(PADDING)).text(
                rect.right_bottom() - Vec2::new(PADDING, PADDING),
                egui::Align2::RIGHT_BOTTOM,
                format!("= {value}"),
                FontId::proportional(15f32),
                visuals.strong_text_color(),
            );
        }
        Some(NodeState::Ready { texture, width, height }) => {
            let scale = THUMBNAIL_SIZE / (*width).max(*height) as f32;
            let size = (Vec2::new(*width as f32, *height as f32) * scale).max(Vec2::splat(4f32));
            let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1f32, 1f32));
            painter.image(*texture, Rect::from_center_size(thumbnail.center(), size), uv, Color32::WHITE);
        }
        Some(NodeState::Failed(problem)) => {
            let galley = painter.layout(
                problem.clone(),
                FontId::proportional(10f32),
                ERROR_COLOR,
                THUMBNAIL_SIZE + 40f32,
            );
            painter.galley(thumbnail.right_top() - Vec2::new(galley.size().x, 0f32), galley, ERROR_COLOR);
        }
        Some(NodeState::Waiting(Some(reason))) => {
            let galley = painter.layout(
                reason.clone(),
                FontId::proportional(10f32),
                visuals.weak_text_color(),
                THUMBNAIL_SIZE + 40f32,
            );
            let color = visuals.weak_text_color();
            painter.galley(thumbnail.right_top() - Vec2::new(galley.size().x, 0f32), galley, color);
        }
        _ if collapsed => (),
        _ => {
            painter.rect_filled(thumbnail, 2f32, visuals.extreme_bg_color);
        }
    }
    if is_output {
        painter.text(
            rect.right_bottom() - Vec2::new(PADDING, 4f32),
            egui::Align2::RIGHT_BOTTOM,
            match marked.in_group {
                true => "→ output",
                false => "→ file",
            },
            FontId::proportional(10f32),
            OUTPUT_COLOR,
        );
    }

    // Collapsed, the port names take the left of the body
    if pinned && collapsed {
        let shift = match is_output {
            true => 44f32,
            false => 0f32,
        };
        painter.text(
            rect.right_bottom() - Vec2::new(PADDING + shift, 4f32),
            egui::Align2::RIGHT_BOTTOM,
            "pinned",
            FontId::proportional(10f32),
            visuals.selection.stroke.color,
        );
    } else if pinned {
        painter.text(
            rect.left_bottom() + Vec2::new(PADDING, -4f32),
            egui::Align2::LEFT_BOTTOM,
            "pinned",
            FontId::proportional(10f32),
            visuals.selection.stroke.color,
        );
    }

    let toggle_response = ui
        .interact(toggle, id.with("collapse"), Sense::click())
        .on_hover_text(match collapsed {
            true => "expand (C)",
            false => "collapse (C)",
        });
    if toggle_response.clicked() {
        actions.push(GraphAction::ToggleCollapse(node.to_string()));
    }

    // Ports; registered after the box so they take its drags
    let slots = op.get_input_slots();
    for (slot, (field, kind, optional, position, alternative)) in slots.iter().zip(&ports.inputs) {
        let connected = slot.node.is_some();
        let color = get_kind_color(*kind);
        match slot.node {
            Some(_) => painter.circle_filled(*position, PORT_RADIUS, color),
            None => painter.circle_stroke(*position, PORT_RADIUS - 1f32, Stroke::new(1.5, color)),
        };
        painter.text(
            *position + Vec2::new(PORT_RADIUS + 4f32, 0f32),
            egui::Align2::LEFT_CENTER,
            field,
            FontId::proportional(11f32),
            visuals.text_color(),
        );
        let port = ui.interact(
            Rect::from_center_size(*position, Vec2::splat(PORT_SNAP)),
            id.with(field),
            Sense::click_and_drag(),
        );
        if port.drag_started() {
            state.wire = Some(WireDrag::FromInput {
                node: node.to_string(),
                field: field.clone(),
                kind: *kind,
                alternative: *alternative,
            });
        }
        if connected {
            port.context_menu(|ui| {
                if ui.button("Disconnect").clicked() {
                    actions.push(GraphAction::Disconnect {
                        node: node.to_string(),
                        field: field.clone(),
                    });
                    ui.close();
                }
            });
        }
        port.on_hover_text(match (slot.node, optional) {
            (Some(source), _) => format!("{field}: {source}; drag to reconnect, drop on nothing to disconnect"),
            (None, true) => format!("{field}: optional, drag to an output to connect"),
            (None, false) => format!("{field}: not connected, drag to an output to connect"),
        });
    }
    for port in &ports.outputs {
        painter.circle_filled(port.position, PORT_RADIUS, get_kind_color(port.kind));
        if !port.label.is_empty() {
            painter.text(
                port.position - Vec2::new(PORT_RADIUS + 4f32, 0f32),
                egui::Align2::RIGHT_CENTER,
                &port.label,
                FontId::proportional(11f32),
                visuals.text_color(),
            );
        }
        let output = ui.interact(
            Rect::from_center_size(port.position, Vec2::splat(PORT_SNAP)),
            id.with(("output", &port.reference)),
            Sense::drag(),
        );
        if output.drag_started() {
            state.wire = Some(WireDrag::FromOutput {
                reference: port.reference.clone(),
                kind: port.kind,
            });
        }
        let kind = match port.kind {
            Kind::Image => "image",
            Kind::Mask => "mask",
            Kind::Number => "number",
            Kind::Text => "text",
        };
        output.on_hover_text(match port.label.is_empty() {
            true => format!("{kind}: drag to an input"),
            false => format!("{}: {kind}, read as \"{}\"; drag to an input", port.label, port.reference),
        });
    }
}
