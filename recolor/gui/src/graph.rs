//! The node graph: boxes with thumbnails and ports, wires between them.
//! Drawing is driven by the pipeline; user actions come back as
//! `GraphAction`s for the app to apply as undoable edits

use std::collections::HashMap;

use eframe::egui::{
    self, Color32, CornerRadius, FontId, Pos2, Rangef, Rect, Sense, Stroke, StrokeKind,
    TextureId, Vec2, containers::DragPanButtons, emath::TSTransform, epaint::CubicBezierShape,
};
use indexmap::IndexMap;
use recolor::pipeline::{Kind, OP_GROUPS, Pipeline};

const NODE_WIDTH: f32 = 260f32;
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
const OUTPUT_COLOR: Color32 = Color32::from_rgb(120, 200, 120);

pub enum GraphAction {
    Select(String),
    /// Show the node in the preview
    Open(String),
    Move { node: String, position: (i32, i32) },
    Connect { node: String, field: &'static str, source: String },
    Disconnect { node: String, field: &'static str },
    Add { type_name: &'static str, position: (i32, i32) },
    Duplicate(String),
    Delete(String),
    ToggleOutput(String),
    /// Keep showing the node in the previews while others are selected
    TogglePin(String),
}

/// Nodes the graph marks
#[derive(Clone, Copy)]
pub struct Marked<'a> {
    pub selected: Option<&'a str>,
    pub pinned: Option<&'a str>,
}

/// What the graph shows about a node besides its settings
pub enum NodeState {
    Ready { texture: TextureId, width: usize, height: usize },
    Failed(String),
    /// No result yet, perhaps with a reason that is not an error
    Waiting(Option<String>),
}

/// A wire being dragged out of a port
#[derive(Clone)]
enum WireDrag {
    FromInput { node: String, field: &'static str, kind: Kind },
    FromOutput { node: String, kind: Kind },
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
}

impl Default for GraphState {
    fn default() -> Self {
        GraphState {
            scene_rect: Rect::ZERO,
            wire: None,
            pointer: None,
            menu_position: None,
        }
    }
}

impl GraphState {
    /// Fits the whole graph into view on the next frame
    pub fn fit(&mut self) {
        self.scene_rect = Rect::ZERO;
    }
}

struct Ports {
    inputs: Vec<(&'static str, Kind, bool, Pos2)>,
    output: Pos2,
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
    }
}

fn get_node_rect(pipeline: &Pipeline, node: &str, position: Pos2) -> Rect {
    let slots = pipeline.nodes[node].get_input_slots().len() as f32;
    let body = (THUMBNAIL_SIZE + 2f32 * PADDING).max(slots * ROW_HEIGHT + 2f32 * PADDING);
    Rect::from_min_size(position, Vec2::new(NODE_WIDTH, HEADER_HEIGHT + body))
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
                (slot.field, slot.kind, slot.optional, position)
            })
            .collect(),
        output: Pos2::new(rect.max.x, first_row),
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

    let scene = egui::Scene::new()
        .zoom_range(Rangef::new(0.1, 2f32))
        // The secondary button opens menus instead of panning
        .drag_pan_buttons(DragPanButtons::PRIMARY | DragPanButtons::MIDDLE);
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
                for (slot, (_, kind, _, to)) in op.get_input_slots().iter().zip(&ports[node.as_str()].inputs) {
                    if let Some(source) = slot.node.and_then(|source| ports.get(source)) {
                        paint_wire(&painter, source.output, *to, get_kind_color(*kind));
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
                show_node(ui, &painter, pipeline, node, *rect, &ports[node], nodes.get(*node), marked, state, &mut actions);
            }

            // The wire being dragged follows the pointer
            if let (Some(wire), Some(pointer)) = (&state.wire, state.pointer) {
                match wire {
                    WireDrag::FromInput { node, field, kind, .. } => {
                        if let Some((_, _, _, port)) = ports[node.as_str()].inputs.iter().find(|input| input.0 == *field) {
                            paint_wire(&painter, pointer, *port, get_kind_color(*kind));
                        }
                    }
                    WireDrag::FromOutput { node, kind } => {
                        paint_wire(&painter, ports[node.as_str()].output, pointer, get_kind_color(*kind));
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
        WireDrag::FromInput { node, field, kind } => {
            let source = ports
                .iter()
                .filter(|(source, _)| *source != node && pipeline.nodes[**source].get_output_kind() == *kind)
                .find(|(_, ports)| is_near(ports.output))
                .map(|(source, _)| source.to_string());
            Some(match source {
                Some(source) => GraphAction::Connect { node: node.clone(), field, source },
                None => GraphAction::Disconnect { node: node.clone(), field },
            })
        }
        WireDrag::FromOutput { node: source, kind } => ports
            .iter()
            .filter(|(target, _)| *target != source)
            .find_map(|(target, ports)| {
                ports
                    .inputs
                    .iter()
                    .find(|(_, input_kind, _, port)| input_kind == kind && is_near(*port))
                    .map(|(field, ..)| GraphAction::Connect {
                        node: target.to_string(),
                        field,
                        source: source.clone(),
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
    rect: Rect,
    ports: &Ports,
    node_state: Option<&NodeState>,
    marked: Marked,
    state: &mut GraphState,
    actions: &mut Vec<GraphAction>,
) {
    let op = &pipeline.nodes[node];
    let visuals = ui.visuals().clone();
    let id = ui.scope_id().with(("node", node));

    let response = ui.interact(rect, id, Sense::click_and_drag());
    if response.clicked() || response.drag_started() {
        actions.push(GraphAction::Select(node.to_string()));
    }
    if response.double_clicked() {
        actions.push(GraphAction::Open(node.to_string()));
    }
    if response.dragged() {
        let position = rect.min + response.drag_delta();
        actions.push(GraphAction::Move {
            node: node.to_string(),
            position: (position.x.round() as i32, position.y.round() as i32),
        });
    }
    let is_output = pipeline.outputs.contains_key(node);
    let pinned = marked.pinned == Some(node);
    response.context_menu(|ui| {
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
    let stroke = match (marked.selected == Some(node), node_state) {
        (true, _) => Stroke::new(2f32, visuals.selection.stroke.color),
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
    painter.text(
        header.left_center() + Vec2::new(PADDING, 0f32),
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

    // Result
    let thumbnail = Rect::from_min_size(
        Pos2::new(rect.max.x - PADDING - THUMBNAIL_SIZE, rect.min.y + HEADER_HEIGHT + PADDING),
        Vec2::splat(THUMBNAIL_SIZE),
    );
    match node_state {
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
        _ => {
            painter.rect_filled(thumbnail, 2f32, visuals.extreme_bg_color);
        }
    }
    if is_output {
        painter.text(
            rect.right_bottom() - Vec2::new(PADDING, 4f32),
            egui::Align2::RIGHT_BOTTOM,
            "→ file",
            FontId::proportional(10f32),
            OUTPUT_COLOR,
        );
    }

    if pinned {
        painter.text(
            rect.left_bottom() + Vec2::new(PADDING, -4f32),
            egui::Align2::LEFT_BOTTOM,
            "pinned",
            FontId::proportional(10f32),
            visuals.selection.stroke.color,
        );
    }

    // Ports; registered after the box so they take its drags
    let slots = op.get_input_slots();
    for (slot, (field, kind, optional, position)) in slots.iter().zip(&ports.inputs) {
        let connected = slot.node.is_some();
        let color = get_kind_color(*kind);
        match slot.node {
            Some(_) => painter.circle_filled(*position, PORT_RADIUS, color),
            None => painter.circle_stroke(*position, PORT_RADIUS - 1f32, Stroke::new(1.5, color)),
        };
        painter.text(
            *position + Vec2::new(PORT_RADIUS + 4f32, 0f32),
            egui::Align2::LEFT_CENTER,
            *field,
            FontId::proportional(11f32),
            visuals.text_color(),
        );
        let port = ui.interact(
            Rect::from_center_size(*position, Vec2::splat(PORT_SNAP)),
            id.with(*field),
            Sense::click_and_drag(),
        );
        if port.drag_started() {
            state.wire = Some(WireDrag::FromInput {
                node: node.to_string(),
                field,
                kind: *kind,
            });
        }
        if connected {
            port.context_menu(|ui| {
                if ui.button("Disconnect").clicked() {
                    actions.push(GraphAction::Disconnect {
                        node: node.to_string(),
                        field,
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
    let kind = op.get_output_kind();
    painter.circle_filled(ports.output, PORT_RADIUS, get_kind_color(kind));
    let output = ui.interact(
        Rect::from_center_size(ports.output, Vec2::splat(PORT_SNAP)),
        id.with("output"),
        Sense::drag(),
    );
    if output.drag_started() {
        state.wire = Some(WireDrag::FromOutput {
            node: node.to_string(),
            kind,
        });
    }
    output.on_hover_text(match kind {
        Kind::Image => "image: drag to an input",
        Kind::Mask => "mask: drag to an input",
    });
}
