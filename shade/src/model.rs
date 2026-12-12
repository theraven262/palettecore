//! What the views read and the edits they make

use std::collections::BTreeSet;

use palettecore::color::ConvertibleColor;
use palettecore::color_palette::RangeDefinition;
use palettecore::palette_edit::{Effect, Effects, Step, apply_steps, create_effect_palette, create_playpal};
use palettecore_widgets::{Numbers, Swatch};
use eframe::egui::Color32;

/// How an index belongs to a range
#[derive(Clone, Copy, PartialEq)]
pub enum Role {
    Core,
    Darker,
    Lighter,
}

/// What the window is for
#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    /// Dividing the palette into ranges
    Ranges,
    /// Changing the colors with a stack of steps
    Colors,
    /// Making the extra palettes of a PLAYPAL from the result
    Effects,
}

/// Which colors are shown
#[derive(Clone, Copy, PartialEq)]
pub enum View {
    Source,
    /// After the selected step and those before it
    Step,
    Result,
}

/// What the grid does with the pointer
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Tool {
    Select,
    Core,
    Extend,
    Erase,
    /// Paints the selected step's weights
    Weight,
}

/// What a view hands back: the hovered index, a range or index picked by a
/// click and indices painted with a tool
#[derive(Default)]
pub struct Interaction {
    pub hovered: Option<usize>,
    pub picked: Option<Pick>,
    /// An index clicked with the Select tool
    pub clicked: Option<usize>,
    pub painted: Vec<usize>,
    /// A button is held over the grid with a painting tool
    pub stroke: bool,
    /// Painting with the secondary button, which erases
    pub erase: bool,
}

impl Interaction {
    pub fn merge(&mut self, other: Interaction) {
        self.hovered = self.hovered.or(other.hovered);
        if other.picked.is_some() {
            self.picked = other.picked;
        }
        self.clicked = self.clicked.or(other.clicked);
        self.painted.extend(other.painted);
        self.stroke |= other.stroke;
        self.erase |= other.erase;
    }
}

pub enum Pick {
    Select(usize),
    /// Ctrl+click: add the range to the chart, or remove it
    Compare(usize),
}

pub struct Model {
    pub mode: Mode,
    /// The palette's colors as loaded
    pub source: Vec<ConvertibleColor>,
    /// Lightness of the source colors as saved
    pub source_lightness: Vec<f32>,
    /// The colors shown, by `view`
    pub swatches: Vec<Swatch>,
    pub definitions: Vec<RangeDefinition>,
    /// Ranges whose core colors contain each index; exactly one when valid
    pub owners: Vec<Vec<usize>>,
    pub selected: Option<usize>,
    pub compared: BTreeSet<usize>,
    pub steps: Vec<Step>,
    pub selected_step: Option<usize>,
    /// Problems running the steps, such as missing ranges
    pub step_problems: Vec<String>,
    pub view: View,
    /// The index last clicked in the colors mode
    pub picked_index: Option<usize>,
    pub tool: Tool,
    /// Weight the Weight tool paints
    pub brush: f32,
    pub show_lightness: bool,
    pub show_indices: bool,
    pub dim_extensions: bool,
    /// The extra palettes, when the edit makes a PLAYPAL
    pub effects: Option<Effects>,
    /// The PLAYPAL palette shown in the effects mode; 0 is the result
    pub shown_palette: usize,
    /// The palette the animation player shows instead, while it shows one
    pub played_palette: Option<usize>,
    pub selected_effect: Option<Effect>,
    /// Editing the selected range's settings of the effect rather than the
    /// defaults
    pub edit_range_effect: bool,
    /// Problems of the effect settings, such as missing ranges
    pub effect_problems: Vec<String>,
}

impl Model {
    pub fn new() -> Self {
        Model {
            mode: Mode::Ranges,
            source: vec![],
            source_lightness: vec![],
            swatches: vec![],
            definitions: vec![],
            owners: vec![],
            selected: None,
            compared: BTreeSet::new(),
            steps: vec![],
            selected_step: None,
            step_problems: vec![],
            view: View::Result,
            picked_index: None,
            tool: Tool::Select,
            brush: 1f32,
            show_lightness: true,
            show_indices: false,
            dim_extensions: false,
            effects: None,
            shown_palette: 0,
            played_palette: None,
            selected_effect: None,
            edit_range_effect: false,
            effect_problems: vec![],
        }
    }

    pub fn set_source(&mut self, source: Vec<ConvertibleColor>) {
        self.source_lightness = source.iter().map(|color| Swatch::create_rounded(color).lightness).collect();
        self.source = source;
        self.update_colors();
    }

    /// Runs the steps the view asks for over the source colors
    pub fn update_colors(&mut self) {
        let (result, problems) = apply_steps(&self.source, &self.definitions, &self.steps);
        self.step_problems = problems;
        let shown = match (self.mode, self.view, self.selected_step) {
            (Mode::Colors, View::Source, _) => self.source.clone(),
            (Mode::Colors, View::Step, Some(step)) => {
                apply_steps(&self.source, &self.definitions, &self.steps[..=step.min(self.steps.len().saturating_sub(1))]).0
            }
            (Mode::Effects, _, _) => self.get_effect_palette(&result).unwrap_or(result),
            _ => result,
        };
        self.effect_problems = match &self.effects {
            Some(effects) => effects.check(&self.definitions),
            None => vec![],
        };
        self.swatches = shown.iter().map(Swatch::create_rounded).collect();
        self.check_ranges();
    }

    /// Every step applied, as saved
    pub fn get_result(&self) -> Vec<ConvertibleColor> {
        apply_steps(&self.source, &self.definitions, &self.steps).0
    }

    /// The result's colors as 8-bit sRGB, as exported
    fn get_rgb8(colors: &[ConvertibleColor]) -> Vec<[u8; 3]> {
        colors
            .iter()
            .map(|color| {
                let [red, green, blue, _] = color.get_rgba8();
                [red, green, blue]
            })
            .collect()
    }

    /// The shown PLAYPAL palette made from the result, when it is one of
    /// an effect's
    fn get_effect_palette(&self, result: &[ConvertibleColor]) -> Option<Vec<ConvertibleColor>> {
        let effects = self.effects.as_ref()?;
        let palette = self.played_palette.unwrap_or(self.shown_palette);
        let (group, position) = effects.layout.get_palette_effect(palette)?;
        let colors = create_effect_palette(&Model::get_rgb8(result), &self.definitions, effects, group, position);
        Some(colors.iter().map(|[red, green, blue]| ConvertibleColor::from_rgba8([*red, *green, *blue, 255])).collect())
    }

    /// Every palette of the PLAYPAL, the result first
    pub fn get_playpal(&self) -> Vec<Vec<[u8; 3]>> {
        let colors = Model::get_rgb8(&self.get_result());
        match &self.effects {
            Some(effects) => create_playpal(&colors, &self.definitions, effects),
            None => vec![colors],
        }
    }

    /// Updates the owners of each index
    pub fn check_ranges(&mut self) {
        let len = self.swatches.len();
        self.owners = vec![vec![]; len];
        for (range, definition) in self.definitions.iter().enumerate() {
            for index in definition.core.iter().filter(|index| **index < len) {
                self.owners[*index].push(range);
            }
        }
    }

    pub fn get_role(&self, range: usize, index: usize) -> Option<Role> {
        let definition = &self.definitions[range];
        if definition.core.contains(&index) {
            Some(Role::Core)
        } else if definition.darker.contains(&index) {
            Some(Role::Darker)
        } else if definition.lighter.contains(&index) {
            Some(Role::Lighter)
        } else {
            None
        }
    }

    /// Members of the range inside the palette, darkest first; ties in
    /// index order, as palettecore orders them
    pub fn get_members_by_lightness(&self, range: usize) -> Vec<usize> {
        let mut members: Vec<usize> = self.definitions[range]
            .get_members()
            .into_iter()
            .filter(|index| *index < self.swatches.len())
            .collect();
        members.sort_by(|a, b| {
            self.swatches[*a]
                .lightness
                .total_cmp(&self.swatches[*b].lightness)
                .then(a.cmp(b))
        });
        members
    }

    /// Core colors of the range inside the palette, darkest first
    pub fn get_core_by_lightness(&self, range: usize) -> Vec<usize> {
        let core = &self.definitions[range].core;
        self.get_members_by_lightness(range)
            .into_iter()
            .filter(|index| core.contains(index))
            .collect()
    }

    /// The color drawn for a member: extensions faded towards the
    /// background when asked, the core never
    pub fn get_shown_color(&self, range: usize, index: usize, background: Color32) -> Color32 {
        let color = self.swatches[index].color;
        match (self.dim_extensions, self.get_role(range, index)) {
            (true, Some(Role::Darker | Role::Lighter)) => color.lerp_to_gamma(background, 0.6),
            _ => color,
        }
    }

    /// The numbers the toggles ask for over colors
    pub fn get_numbers(&self) -> Numbers {
        Numbers {
            lightness: self.show_lightness,
            indices: self.show_indices,
        }
    }

    /// Weight of the index in the selected step, in the colors mode
    pub fn get_shown_weight(&self, index: usize) -> Option<f32> {
        match self.mode {
            Mode::Colors => Some(self.steps.get(self.selected_step?)?.get_weight(index)),
            Mode::Ranges | Mode::Effects => None,
        }
    }

    /// The color's index, lightness and value, and the ranges it is in
    pub fn describe(&self, index: usize) -> (String, String) {
        let swatch = &self.swatches[index];
        let [red, green, blue, _] = swatch.color.to_array();
        let ranges: Vec<String> = (0..self.definitions.len())
            .filter_map(|range| {
                let role = match self.get_role(range, index)? {
                    Role::Core => "",
                    Role::Darker => " (darker)",
                    Role::Lighter => " (lighter)",
                };
                Some(format!("{}{role}", self.definitions[range].name))
            })
            .collect();
        let mut details = format!("index {index} · lightness {:.1}", swatch.lightness);
        if let Some(source) = self.source_lightness.get(index)
            && self.mode == Mode::Colors
            && (source - swatch.lightness).abs() >= 0.05
        {
            details += &format!(" (source {source:.1})");
        }
        details += &format!(" · #{red:02x}{green:02x}{blue:02x}");
        if let Some(weight) = self.get_shown_weight(index) {
            details += &format!(" · weight {weight:.2}");
        }
        (
            details,
            match ranges.is_empty() {
                true => "in no range".to_string(),
                false => format!("in {}", ranges.join(", ")),
            },
        )
    }

    /// Mean lightness of the range's core colors, which splits its
    /// extensions into darker and lighter ones
    fn get_core_lightness(&self, range: usize) -> f32 {
        let core: Vec<f32> = self.definitions[range]
            .core
            .iter()
            .filter_map(|index| self.swatches.get(*index))
            .map(|swatch| swatch.lightness)
            .collect();
        match core.is_empty() {
            true => 50f32,
            false => core.iter().sum::<f32>() / core.len() as f32,
        }
    }

    /// Applies a painting tool to one index
    pub fn apply_tool(&mut self, tool: Tool, erase: bool, index: usize) {
        if tool == Tool::Weight {
            let brush = self.brush;
            if let Some(step) = self.selected_step.and_then(|step| self.steps.get_mut(step)) {
                match erase || brush <= 0f32 {
                    true => step.weights.remove(&index),
                    false => step.weights.insert(index, brush),
                };
            }
            return;
        }
        let Some(range) = self.selected.filter(|range| *range < self.definitions.len()) else {
            return;
        };
        let tool = match erase {
            true => Tool::Erase,
            false => tool,
        };
        let remove = |indices: &mut Vec<usize>| indices.retain(|other| *other != index);
        let insert = |indices: &mut Vec<usize>| {
            if let Err(position) = indices.binary_search(&index) {
                indices.insert(position, index);
            }
        };
        match tool {
            Tool::Select | Tool::Weight => (),
            Tool::Core => {
                for definition in &mut self.definitions {
                    remove(&mut definition.core);
                }
                let definition = &mut self.definitions[range];
                remove(&mut definition.darker);
                remove(&mut definition.lighter);
                insert(&mut definition.core);
            }
            // The range's own core colors stay as they are, so a stroke
            // across them does not leave them without a range
            Tool::Extend if self.definitions[range].core.contains(&index) => (),
            Tool::Extend => {
                let darker = self.swatches[index].lightness < self.get_core_lightness(range);
                let definition = &mut self.definitions[range];
                remove(&mut definition.darker);
                remove(&mut definition.lighter);
                insert(match darker {
                    true => &mut definition.darker,
                    false => &mut definition.lighter,
                });
            }
            Tool::Erase => {
                let definition = &mut self.definitions[range];
                remove(&mut definition.core);
                remove(&mut definition.darker);
                remove(&mut definition.lighter);
            }
        }
    }

    /// Keeps the selected and compared ranges and the selected step among
    /// those that exist
    pub fn fix_selection(&mut self) {
        let count = self.definitions.len();
        if self.selected.is_some_and(|range| range >= count) {
            self.selected = count.checked_sub(1);
        }
        self.compared.retain(|range| *range < count);
        if self.selected.is_none() && count > 0 {
            self.selected = Some(0);
        }
        let steps = self.steps.len();
        if self.selected_step.is_some_and(|step| step >= steps) {
            self.selected_step = steps.checked_sub(1);
        }
        if self.picked_index.is_some_and(|index| index >= self.swatches.len()) {
            self.picked_index = None;
        }
    }

    /// Follows ranges to their new positions; `None` drops them
    pub fn move_selection(&mut self, get_position: impl Fn(usize) -> Option<usize>) {
        self.selected = self.selected.and_then(&get_position);
        self.compared = self.compared.iter().filter_map(|range| get_position(*range)).collect();
        self.fix_selection();
    }
}
