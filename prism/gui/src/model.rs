//! The palettes loaded, the mapping edited, and what follows from them

use std::collections::BTreeSet;
use std::path::Path;

use palettecore::LoadedImage;
use palettecore::color_palette::{Palette, PaletteIndex, PaletteMapping, StoredMapping};
use palettecore_widgets::{Numbers, Swatch};

/// A range of a palette, as the views use it
pub struct RangeInfo {
    pub name: String,
    /// Core colors, darkest first
    pub core: Vec<usize>,
    /// Core colors and extensions, darkest first, as quantising picks
    /// among them
    pub members: Vec<usize>,
}

impl RangeInfo {
    pub fn is_core(&self, index: usize) -> bool {
        self.core.contains(&index)
    }
}

/// A palette with its ranges
pub struct Side {
    pub palette: Palette,
    /// Colors with the lightness palettecore maps by
    pub swatches: Vec<Swatch>,
    pub ranges: Vec<RangeInfo>,
    /// Range whose core holds each index
    pub owner: Vec<usize>,
}

impl Side {
    pub fn load(palette: &Path, ranges: &Path) -> Result<Self, String> {
        let image = LoadedImage::load(palette).map_err(|error| error.to_string())?;
        let palette = Palette::new(image, ranges).map_err(|error| error.to_string())?;
        Ok(Side::create(palette))
    }

    fn create(palette: Palette) -> Self {
        let swatches = create_swatches(&palette);
        let set = palette.get_range_set();
        let ranges: Vec<RangeInfo> = set
            .get_range_ids()
            .map(|id| {
                let members: Vec<usize> = palette
                    .get_members_by_lightness(id)
                    .iter()
                    .map(|(_, index)| index.get_position())
                    .collect();
                let core_set: BTreeSet<usize> = set.get_core_colors(id).iter().map(|index| index.get_position()).collect();
                RangeInfo {
                    name: set.get_range_name(id).to_string(),
                    core: members.iter().copied().filter(|index| core_set.contains(index)).collect(),
                    members,
                }
            })
            .collect();
        let mut owner = vec![0; palette.len()];
        for (position, range) in ranges.iter().enumerate() {
            for index in &range.core {
                owner[*index] = position;
            }
        }
        Side {
            palette,
            swatches,
            ranges,
            owner,
        }
    }

    pub fn find_range(&self, name: &str) -> Option<usize> {
        self.ranges.iter().position(|range| range.name == name)
    }
}

fn create_swatches(palette: &Palette) -> Vec<Swatch> {
    (0..palette.len())
        .map(|position| {
            let index = PaletteIndex::from(position);
            Swatch::create_exact(&palette.get_color(index), palette.get_lightness(index))
        })
        .collect()
}

/// The source palette transformed and mapped
pub struct Mapped {
    /// Source colors after the transforms, with the lightness they are
    /// mapped by
    pub transformed: Vec<Swatch>,
    /// Target index of each source index; None where its range is not
    /// mapped
    pub targets: Vec<Option<usize>>,
    /// The targets without overrides: what lightness and spreading give
    pub natural: Vec<Option<usize>>,
    /// Source indices whose target is darker than that of a darker color
    /// of their range, or lighter than that of a lighter one
    pub out_of_order: Vec<bool>,
    /// Source indices mapped to each target index
    pub users: Vec<Vec<usize>>,
    pub problems: Vec<String>,
}

/// What the pointer is on, in any view
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Focus {
    Source(usize),
    Target(usize),
}

pub struct Model {
    pub source: Option<Side>,
    pub target: Option<Side>,
    /// The mapping as edited
    pub edit: StoredMapping,
    pub mapped: Option<Mapped>,
    /// Source ranges left out of the graph
    pub hidden: BTreeSet<String>,
    pub numbers: Numbers,
    /// Mark where source colors were before the transforms
    pub show_before: bool,
}

impl Model {
    pub fn new() -> Self {
        Model {
            source: None,
            target: None,
            edit: StoredMapping::default(),
            mapped: None,
            hidden: BTreeSet::new(),
            numbers: Numbers {
                lightness: true,
                indices: false,
            },
            show_before: true,
        }
    }

    /// Transforms and maps the source palette again
    pub fn update(&mut self) {
        let (Some(source), Some(target)) = (&self.source, &self.target) else {
            self.mapped = None;
            return;
        };
        let transformed = source.palette.clone().apply_source_transforms(&self.edit.transforms);
        let (mapping, problems) =
            PaletteMapping::create_lenient(&self.edit, source.palette.get_range_set(), target.palette.get_range_set());
        let get_positions = |mapping: &PaletteMapping| -> Vec<Option<usize>> {
            transformed
                .get_mapped_indices(mapping, &target.palette)
                .into_iter()
                .map(|index| index.map(|index| index.get_position()))
                .collect()
        };
        let targets = get_positions(&mapping);
        let natural = get_positions(&mapping.create_without_overrides());
        let mut users = vec![vec![]; target.palette.len()];
        for (index, mapped) in targets.iter().enumerate() {
            if let Some(mapped) = mapped {
                users[*mapped].push(index);
            }
        }
        let transformed_swatches = create_swatches(&transformed);
        // Pairs of a range's colors whose targets go the other way round
        let mut out_of_order = vec![false; targets.len()];
        for range in &source.ranges {
            let placed: Vec<(f32, f32, usize)> = range
                .core
                .iter()
                .filter_map(|index| {
                    let target_index = targets[*index]?;
                    Some((transformed_swatches[*index].lightness, target.swatches[target_index].lightness, *index))
                })
                .collect();
            for (lightness, target_lightness, index) in &placed {
                for (other_lightness, other_target, other) in &placed {
                    if lightness < other_lightness && target_lightness > other_target {
                        out_of_order[*index] = true;
                        out_of_order[*other] = true;
                    }
                }
            }
        }
        self.mapped = Some(Mapped {
            transformed: transformed_swatches,
            targets,
            natural,
            out_of_order,
            users,
            problems,
        });
    }

    /// Source indices the focus is on: the one pointed at, or those
    /// mapped to the target color pointed at
    pub fn get_focused_sources(&self, focus: Option<Focus>) -> Vec<usize> {
        match (focus, &self.mapped) {
            (Some(Focus::Source(index)), _) => vec![index],
            (Some(Focus::Target(index)), Some(mapped)) => mapped.users.get(index).cloned().unwrap_or_default(),
            _ => vec![],
        }
    }

    /// Target indices the focus is on
    pub fn get_focused_targets(&self, focus: Option<Focus>) -> Vec<usize> {
        match (focus, &self.mapped) {
            (Some(Focus::Target(index)), _) => vec![index],
            (Some(Focus::Source(index)), Some(mapped)) => mapped.targets.get(index).copied().flatten().into_iter().collect(),
            _ => vec![],
        }
    }

    /// Whether the target color is in the target range the source
    /// color's range maps to
    pub fn can_override(&self, source_index: usize, target_index: usize) -> bool {
        let (Some(source), Some(target)) = (&self.source, &self.target) else {
            return false;
        };
        let range = &source.ranges[source.owner[source_index]];
        self.edit
            .get_target(&range.name)
            .and_then(|name| target.find_range(name))
            .is_some_and(|target_range| target.ranges[target_range].members.contains(&target_index))
    }

    /// Overrides that give what the colors would map to anyway
    pub fn get_redundant_overrides(&self) -> Vec<usize> {
        let Some(mapped) = &self.mapped else {
            return vec![];
        };
        self.edit
            .overrides
            .iter()
            .filter(|(from, to)| mapped.natural.get(*from) == Some(&Some(*to)))
            .map(|(from, _)| *from)
            .collect()
    }

    /// Colors of the source range and how many target colors they become
    pub fn get_counts(&self, range: &RangeInfo) -> Option<(usize, usize)> {
        let mapped = self.mapped.as_ref()?;
        let targets: BTreeSet<usize> = range.core.iter().filter_map(|index| mapped.targets[*index]).collect();
        Some((range.core.len(), targets.len()))
    }

    /// Lines about the color pointed at
    pub fn describe(&self, focus: Option<Focus>) -> Vec<String> {
        let (Some(source), Some(target), Some(mapped)) = (&self.source, &self.target, &self.mapped) else {
            return vec![];
        };
        let describe_target = |index: usize| {
            let owner = &target.ranges[target.owner[index]];
            format!("target {index} · {} · lightness {:.1}", owner.name, target.swatches[index].lightness)
        };
        match focus {
            Some(Focus::Source(index)) => {
                let range = &source.ranges[source.owner[index]];
                let mut lines = vec![format!(
                    "source {index} · {} · lightness {:.1} → {:.1} transformed",
                    range.name, source.swatches[index].lightness, mapped.transformed[index].lightness
                )];
                match mapped.targets[index] {
                    Some(target_index) => {
                        let mut line = format!("→ {}", describe_target(target_index));
                        if let Some(natural) = mapped.natural[index].filter(|_| self.edit.get_override(index).is_some()) {
                            line += &format!(" · overridden, natural {natural}");
                        }
                        if mapped.out_of_order[index] {
                            line += " · out of order";
                        }
                        lines.push(line);
                        let others: Vec<String> = mapped.users[target_index]
                            .iter()
                            .filter(|other| **other != index)
                            .map(|other| other.to_string())
                            .collect();
                        if !others.is_empty() {
                            lines.push(format!("shares it with {}", others.join(", ")));
                        }
                    }
                    None => lines.push(format!("{} is not mapped", range.name)),
                }
                lines
            }
            Some(Focus::Target(index)) => {
                let users = &mapped.users[index];
                let mut lines = vec![describe_target(index)];
                lines.push(match users.is_empty() {
                    true => "no source color maps here".to_string(),
                    false => format!(
                        "from {}",
                        users.iter().map(|user| user.to_string()).collect::<Vec<_>>().join(", ")
                    ),
                });
                lines
            }
            None => vec![],
        }
    }
}
