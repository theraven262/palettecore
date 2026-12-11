use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;

use serde::Deserialize;

use super::{Palette, PaletteIndex, RangeId, RangeSet, SourceTransform};
use crate::error::{MappingError, PaletteError};
use crate::indexed_image::{IndexedImage, Pixel};
use crate::placement::Placement;

/// A mapping file: transforms of the source palette's lightness,
/// (source, target) range name pairs, source ranges whose colors are
/// spread over their target range, and target colors chosen by hand.
/// Older files hold the pairs alone
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StoredMapping {
    pub transforms: Vec<SourceTransform>,
    pub pairs: Vec<(String, String)>,
    /// Source ranges whose colors keep apart, with the reach: the most
    /// lightness error, in total, taken on to avoid one shared target
    /// color
    pub spread: Vec<(String, f32)>,
    /// (source index, target index): the target color of a source color,
    /// in place of the one its lightness gives
    pub overrides: Vec<(usize, usize)>,
}

#[derive(Deserialize)]
struct FullMapping {
    #[serde(default)]
    transforms: Vec<SourceTransform>,
    pairs: Vec<(String, String)>,
    #[serde(default)]
    spread: Vec<(String, f32)>,
    #[serde(default)]
    overrides: Vec<(usize, usize)>,
}

impl StoredMapping {
    pub fn load(path: &Path) -> Result<Self, PaletteError> {
        let text = fs::read_to_string(path).map_err(|error| MappingError::ReadError {
            inner: format!("{}: {error}", path.display()),
        })?;
        StoredMapping::parse(&text).map_err(|error| {
            MappingError::ReadError {
                inner: format!("{}: {error}", path.display()),
            }
            .into()
        })
    }

    fn parse(text: &str) -> Result<Self, ron::error::SpannedError> {
        match ron::from_str::<Vec<(String, String)>>(text) {
            Ok(pairs) => Ok(StoredMapping {
                pairs,
                ..Default::default()
            }),
            // A list that does not read is reported as a list
            Err(error) if text.trim_start().starts_with('[') => Err(error),
            Err(_) => ron::from_str::<FullMapping>(text).map(|full| StoredMapping {
                transforms: full.transforms,
                pairs: full.pairs,
                spread: full.spread,
                overrides: full.overrides,
            }),
        }
    }

    /// The file's text: always with transforms, which may be none, one
    /// pair per line as older files have them, and spreading and
    /// overrides only when there are any
    pub fn create_source(&self) -> String {
        let mut source = String::from("(\n    transforms: [\n");
        for transform in &self.transforms {
            let line = match transform {
                SourceTransform::Multiply { factor } => format!("Multiply(factor: {factor:?})"),
                SourceTransform::Contrast { amount, pivot: None } => format!("Contrast(amount: {amount:?})"),
                SourceTransform::Contrast {
                    amount,
                    pivot: Some(pivot),
                } => format!("Contrast(amount: {amount:?}, pivot: Some({pivot:?}))"),
            };
            source += &format!("        {line},\n");
        }
        source += "    ],\n    pairs: [\n";
        for (from, to) in &self.pairs {
            source += &format!("        ({from:?}, {to:?}),\n");
        }
        source += "    ],\n";
        if !self.spread.is_empty() {
            source += "    spread: [\n";
            for (name, reach) in &self.spread {
                source += &format!("        ({name:?}, {reach:?}),\n");
            }
            source += "    ],\n";
        }
        if !self.overrides.is_empty() {
            source += "    overrides: [\n";
            for (from, to) in &self.overrides {
                source += &format!("        ({from}, {to}),\n");
            }
            source += "    ],\n";
        }
        source + ")\n"
    }

    pub fn get_target(&self, source: &str) -> Option<&str> {
        self.pairs.iter().find(|(from, _)| from == source).map(|(_, to)| to.as_str())
    }

    /// Maps the source range to `target`, or unmaps it
    pub fn set_target(&mut self, source: &str, target: Option<String>) {
        let position = self.pairs.iter().position(|(from, _)| from == source);
        match (position, target) {
            (Some(position), Some(target)) => self.pairs[position].1 = target,
            (Some(position), None) => {
                self.pairs.remove(position);
            }
            (None, Some(target)) => self.pairs.push((source.to_string(), target)),
            (None, None) => (),
        }
    }

    /// The reach of a source range whose colors are spread
    pub fn get_spread(&self, source: &str) -> Option<f32> {
        self.spread.iter().find(|(name, _)| name == source).map(|(_, reach)| *reach)
    }

    /// Spreads a source range's colors with `reach`, or stops spreading
    /// them
    pub fn set_spread(&mut self, source: &str, reach: Option<f32>) {
        let position = self.spread.iter().position(|(name, _)| name == source);
        match (position, reach) {
            (Some(position), Some(reach)) => self.spread[position].1 = reach,
            (Some(position), None) => {
                self.spread.remove(position);
            }
            (None, Some(reach)) => self.spread.push((source.to_string(), reach)),
            (None, None) => (),
        }
    }

    pub fn get_override(&self, source: usize) -> Option<usize> {
        self.overrides.iter().find(|(from, _)| *from == source).map(|(_, to)| *to)
    }

    /// Sets the target color of a source color, or removes its override;
    /// overrides stay ordered by source index
    pub fn set_override(&mut self, source: usize, target: Option<usize>) {
        self.overrides.retain(|(from, _)| *from != source);
        if let Some(target) = target {
            let position = self.overrides.partition_point(|(from, _)| *from < source);
            self.overrides.insert(position, (source, target));
        }
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        fs::write(path, self.create_source())
    }
}

/// Source range to target range assignments, resolved against the ranges
/// of both palettes when loaded, with spreading and overrides when
/// between palettes
#[derive(Debug, Clone)]
pub struct PaletteMapping {
    /// Target of each source range; None leaves the range untouched
    targets: Vec<Option<RangeId>>,
    /// Reach of each source range whose colors are spread
    spread: Vec<Option<f32>>,
    /// Target index of source indices chosen by hand
    overrides: BTreeMap<usize, usize>,
}

impl PaletteMapping {
    /// Mapping between two palettes, with its spreading and overrides;
    /// every source range must be mapped
    pub fn load_between(
        path: &Path,
        source: &RangeSet,
        target: &RangeSet,
    ) -> Result<Self, PaletteError> {
        let stored = StoredMapping::load(path)?;
        let (mapping, problems) = PaletteMapping::create_lenient(&stored, source, target);
        match problems.is_empty() {
            true => Ok(mapping),
            false => Err(MappingError::InvalidMapping {
                path: path.display().to_string(),
                problems,
            }
            .into()),
        }
    }

    /// Mapping within one palette; unmapped ranges are left untouched
    pub fn load_within(path: &Path, ranges: &RangeSet) -> Result<Self, PaletteError> {
        let pairs = PaletteMapping::read_pairs(path)?;
        PaletteMapping::create(&pairs, ranges, ranges, false, &path.display().to_string())
    }

    /// Mapping between two palettes from (source, target) range name pairs;
    /// every source range must be mapped
    pub fn create_between(
        pairs: &[(String, String)],
        source: &RangeSet,
        target: &RangeSet,
    ) -> Result<Self, PaletteError> {
        PaletteMapping::create(pairs, source, target, true, "")
    }

    /// Mapping within one palette from (source, target) range name pairs;
    /// unmapped ranges are left untouched
    pub fn create_within(pairs: &[(String, String)], ranges: &RangeSet) -> Result<Self, PaletteError> {
        PaletteMapping::create(pairs, ranges, ranges, false, "")
    }

    /// The (source, target) range name pairs of a .map file, unchecked;
    /// transforms, spreading and overrides the file holds are left out
    pub fn read_pairs(path: &Path) -> Result<Vec<(String, String)>, PaletteError> {
        Ok(StoredMapping::load(path)?.pairs)
    }

    /// Mapping between two palettes as stored, leaving out what cannot
    /// be resolved: unknown ranges, unmapped source ranges and overrides
    /// outside the target range; also returns the problems, as
    /// `load_between` would
    pub fn create_lenient(stored: &StoredMapping, source: &RangeSet, target: &RangeSet) -> (Self, Vec<String>) {
        let (mut mapping, mut problems) = PaletteMapping::resolve(&stored.pairs, source, target, true);
        for (name, reach) in &stored.spread {
            match source.get_range_id(&name.as_str().into()) {
                Ok(range) => mapping.spread[range.get_position()] = Some(reach.max(0f32)),
                Err(_) => problems.push(format!("spread source range \"{name}\" does not exist")),
            }
        }
        for (from, to) in &stored.overrides {
            let problem = if *from >= source.get_palette_len() {
                Some(format!("override of source color {from}: the source palette has no such color"))
            } else if mapping.overrides.contains_key(from) {
                Some(format!("source color {from} is overridden more than once"))
            } else {
                let range = source.get_core_range(PaletteIndex::from(*from));
                match mapping.get_target_range(range) {
                    None => Some(format!(
                        "override of source color {from}: its range \"{}\" is not mapped",
                        source.get_range_name(range)
                    )),
                    Some(target_range) if !target.get_member_colors(target_range).contains(&PaletteIndex::from(*to)) => {
                        Some(format!(
                            "override of source color {from}: target color {to} is not in \"{}\"",
                            target.get_range_name(target_range)
                        ))
                    }
                    Some(_) => None,
                }
            };
            match problem {
                Some(problem) => problems.push(problem),
                None => {
                    mapping.overrides.insert(*from, *to);
                }
            }
        }
        (mapping, problems)
    }

    /// The same mapping with no overrides: what lightness and spreading
    /// give
    pub fn create_without_overrides(&self) -> Self {
        PaletteMapping {
            overrides: BTreeMap::new(),
            ..self.clone()
        }
    }

    /// `origin` names the mapping in problems: its path, or empty
    fn create(
        pairs: &[(String, String)],
        source: &RangeSet,
        target: &RangeSet,
        require_complete: bool,
        origin: &str,
    ) -> Result<Self, PaletteError> {
        let (mapping, problems) = PaletteMapping::resolve(pairs, source, target, require_complete);
        if !problems.is_empty() {
            return Err(MappingError::InvalidMapping {
                path: origin.to_string(),
                problems,
            }
            .into());
        }
        Ok(mapping)
    }

    /// The pairs that resolve, and the problems with the others
    fn resolve(
        pairs: &[(String, String)],
        source: &RangeSet,
        target: &RangeSet,
        require_complete: bool,
    ) -> (Self, Vec<String>) {
        let mut problems = vec![];
        let mut assigned: HashMap<RangeId, &str> = HashMap::new();
        let mut targets = vec![None; source.get_range_count()];
        for (source_name, target_name) in pairs {
            let source_range = source.get_range_id(&source_name.as_str().into());
            let target_range = target.get_range_id(&target_name.as_str().into());
            if source_range.is_err() {
                problems.push(format!("source range \"{source_name}\" does not exist"));
            }
            if target_range.is_err() {
                problems.push(format!("target range \"{target_name}\" does not exist"));
            }
            let (Ok(source_range), Ok(target_range)) = (source_range, target_range) else {
                continue;
            };
            match assigned.insert(source_range, target_name) {
                Some(previous) if previous != target_name => problems.push(format!(
                    "source range \"{source_name}\" is mapped to both \"{previous}\" and \"{target_name}\""
                )),
                _ => targets[source_range.get_position()] = Some(target_range),
            }
        }
        if require_complete {
            source
                .get_range_ids()
                .filter(|range| targets[range.get_position()].is_none())
                .for_each(|range| {
                    problems.push(format!(
                        "source range \"{}\" is not mapped",
                        source.get_range_name(range)
                    ))
                });
        }
        let spread = vec![None; targets.len()];
        (
            PaletteMapping {
                targets,
                spread,
                overrides: BTreeMap::new(),
            },
            problems,
        )
    }

    pub fn get_target_range(&self, source: RangeId) -> Option<RangeId> {
        self.targets.get(source.get_position()).copied().flatten()
    }
}

impl Palette {
    /// Replaces each color with the color of its mapped target range in
    /// `target_palette` nearest in perceived lightness
    pub fn transform_into(
        self,
        mapping: &PaletteMapping,
        target_palette: &Palette,
    ) -> Result<Self, PaletteError> {
        let colors = self
            .get_mapped_indices(mapping, target_palette)
            .into_iter()
            .enumerate()
            .map(|(position, index)| {
                let index = index.ok_or_else(|| MappingError::Unmapped {
                    name: self
                        .ranges
                        .get_range_name(self.ranges.get_core_range(PaletteIndex::from(position)))
                        .clone(),
                })?;
                Ok(target_palette.colors[index.get_position()])
            })
            .collect::<Result<Vec<_>, PaletteError>>()?;
        Ok(self.replace_colors(colors))
    }

    /// The color of `target_palette` each color maps to, or None where
    /// its range is not mapped: the member of its range's target range
    /// nearest in perceived lightness, or for ranges spread, as
    /// `spread_targets` assigns them; then the overrides
    pub fn get_mapped_indices(
        &self,
        mapping: &PaletteMapping,
        target_palette: &Palette,
    ) -> Vec<Option<PaletteIndex>> {
        let mut mapped: Vec<Option<PaletteIndex>> = (0..self.len())
            .map(|position| {
                let source_range = self.ranges.get_core_range(PaletteIndex::from(position));
                mapping
                    .get_target_range(source_range)
                    .map(|range| target_palette.quantise_in_range(range, self.lightness[position]))
            })
            .collect();
        for range in self.ranges.get_range_ids() {
            let (Some(reach), Some(target_range)) = (mapping.spread[range.get_position()], mapping.get_target_range(range)) else {
                continue;
            };
            let mut sources: Vec<(f32, PaletteIndex)> = self
                .ranges
                .get_core_colors(range)
                .iter()
                .map(|index| (self.lightness[index.get_position()], *index))
                .collect();
            sources.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let members = target_palette.get_members_by_lightness(target_range);
            let source_lightness: Vec<f32> = sources.iter().map(|(lightness, _)| *lightness).collect();
            let target_lightness: Vec<f32> = members.iter().map(|(lightness, _)| *lightness).collect();
            for ((_, index), chosen) in sources.iter().zip(spread_targets(&source_lightness, &target_lightness, reach)) {
                mapped[index.get_position()] = Some(members[chosen].1);
            }
        }
        for (from, to) in &mapping.overrides {
            mapped[*from] = Some(PaletteIndex::from(*to));
        }
        mapped
    }

    /// Moves pixels of each mapped range into its target range, quantising
    /// their real lightness there; unmapped pixels are left untouched
    /// Moves every pixel into the range of the pixel of `guide` placed over
    /// it, re-quantised from its real lightness. Pixels the guide doesn't
    /// cover, or covers with a fully transparent pixel, are unchanged
    pub fn remap_image_by(
        &self,
        image: &IndexedImage,
        guide: &IndexedImage,
        placement: Placement,
    ) -> IndexedImage {
        let pixels = image
            .pixels
            .iter()
            .enumerate()
            .map(|(position, pixel)| {
                let (x, y) = (position % image.width, position / image.width);
                match placement.locate(x, y, guide.width, guide.height) {
                    Some(source) if guide.pixels[source].alpha > 0f32 => {
                        let range = guide.pixels[source].range;
                        Pixel {
                            index: self.quantise_in_range(range, pixel.real_lightness),
                            range,
                            ..*pixel
                        }
                    }
                    _ => *pixel,
                }
            })
            .collect();
        IndexedImage::create_from_pixels(image.width, image.height, pixels)
    }

    pub fn remap_image(&self, image: &IndexedImage, mapping: &PaletteMapping) -> IndexedImage {
        let pixels = image
            .pixels
            .iter()
            .map(|pixel| match mapping.get_target_range(pixel.range) {
                Some(range) => Pixel {
                    index: self.quantise_in_range(range, pixel.real_lightness),
                    range,
                    ..*pixel
                },
                None => *pixel,
            })
            .collect();
        IndexedImage::create_from_pixels(image.width, image.height, pixels)
    }
}

/// Targets for colors of lightness `sources` among colors of lightness
/// `targets`, both darkest first, as positions in `targets`: in the same
/// order as the sources, as near in lightness as can be, and apart unless
/// keeping two colors apart would cost more than `reach` of lightness
/// error in total. Colors of the same lightness share a target freely.
/// Ties go to the darker targets
pub fn spread_targets(sources: &[f32], targets: &[f32], reach: f32) -> Vec<usize> {
    let (count, choices) = (sources.len(), targets.len());
    if count == 0 || choices == 0 {
        return vec![0; count];
    }
    // cost[i][j]: least cost of the first i + 1 sources with source i on
    // target j; came[i][j]: the target of source i − 1 on that path
    let mut cost = vec![vec![0f64; choices]; count];
    let mut came = vec![vec![0usize; choices]; count];
    for (j, target) in targets.iter().enumerate() {
        cost[0][j] = (sources[0] - target).abs() as f64;
    }
    for i in 1..count {
        let penalty = match sources[i] == sources[i - 1] {
            true => 0f64,
            false => reach as f64,
        };
        // Cheapest target below j for the previous source, darkest on ties
        let mut best_below: Option<(f64, usize)> = None;
        for j in 0..choices {
            let shared = cost[i - 1][j] + penalty;
            let error = (sources[i] - targets[j]).abs() as f64;
            // Apart on ties
            let (previous_cost, previous) = match best_below {
                Some((below, k)) if below <= shared => (below, k),
                _ => (shared, j),
            };
            cost[i][j] = previous_cost + error;
            came[i][j] = previous;
            if best_below.is_none_or(|(below, _)| cost[i - 1][j] < below) {
                best_below = Some((cost[i - 1][j], j));
            }
        }
    }
    let mut chosen = vec![0usize; count];
    chosen[count - 1] = (0..choices)
        .min_by(|a, b| cost[count - 1][*a].total_cmp(&cost[count - 1][*b]))
        .unwrap_or(0);
    for i in (1..count).rev() {
        chosen[i - 1] = came[i][chosen[i]];
    }
    chosen
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::{ConvertibleColor, PaletteColor};
    use crate::color_palette::RangeDefinition;

    /// Grays and reds, each a range: `(name, colors)`
    fn create_palette(ranges: &[(&str, &[[u8; 3]])]) -> Palette {
        let mut colors = vec![];
        let mut definitions = vec![];
        for (name, members) in ranges {
            let start = colors.len();
            colors.extend(members.iter().map(|[red, green, blue]| {
                PaletteColor::from(ConvertibleColor::from_rgba8([*red, *green, *blue, 255]))
            }));
            definitions.push(RangeDefinition {
                name: name.to_string(),
                core: (start..colors.len()).collect(),
                ..Default::default()
            });
        }
        let ranges = RangeSet::create_from_definitions(&definitions, colors.len()).unwrap();
        let len = colors.len() as u32;
        Palette::create_from_colors(colors, ranges, len, 1)
    }

    fn create_grays() -> Palette {
        create_palette(&[
            ("Gray", &[[20, 20, 20], [70, 70, 70], [120, 120, 120], [170, 170, 170], [220, 220, 220]]),
            ("Red", &[[90, 10, 10], [160, 30, 30], [230, 60, 60]]),
        ])
    }

    #[test]
    fn pair_lists_read_without_transforms() {
        let stored = StoredMapping::parse("[\n    (\"A\", \"B\"),\n    (\"C\", \"D\"),\n]\n").unwrap();
        assert!(stored.transforms.is_empty());
        assert_eq!(stored.pairs, vec![("A".into(), "B".into()), ("C".into(), "D".into())]);
        assert!(StoredMapping::parse("[(\"A\")]").is_err());
    }

    #[test]
    fn saved_mappings_read_back_unchanged() {
        let stored = StoredMapping {
            transforms: vec![
                SourceTransform::Multiply { factor: 1f32 + 0.175 },
                SourceTransform::Contrast { amount: -0.2, pivot: None },
                SourceTransform::Contrast { amount: 0.3, pivot: Some(42.5) },
            ],
            pairs: vec![("Gray \"light\"".into(), "Grayscale".into()), ("Red".into(), "Red".into())],
            spread: vec![("Red".into(), 6.5)],
            overrides: vec![(3, 12), (40, 7)],
        };
        let source = stored.create_source();
        assert_eq!(StoredMapping::parse(&source).unwrap(), stored);
        // Factors survive bit for bit, so saved files map as the CLI does
        let SourceTransform::Multiply { factor } = StoredMapping::parse(&source).unwrap().transforms[0] else {
            panic!("not a multiply");
        };
        assert_eq!(factor.to_bits(), (1f32 + 0.175).to_bits());
        let empty = StoredMapping::default();
        assert_eq!(StoredMapping::parse(&empty.create_source()).unwrap(), empty);
    }

    #[test]
    fn multiply_matches_brighten() {
        let brightened = create_grays().brighten(0.175);
        let multiplied = create_grays().apply_source_transforms(&[SourceTransform::Multiply { factor: 1f32 + 0.175 }]);
        assert_eq!(brightened.lightness, multiplied.lightness);
    }

    #[test]
    fn contrast_spreads_around_the_range_middle() {
        let palette = create_grays();
        let middle = palette.get_range_middle(palette.ranges.get_core_range(PaletteIndex::from(0usize)));
        let spread = create_grays().apply_source_transforms(&[SourceTransform::Contrast { amount: 0.5, pivot: None }]);
        for position in 1..4 {
            let expected = middle + (palette.lightness[position] - middle) * 1.5;
            assert!((spread.lightness[position] - expected).abs() < 0.2, "{position}: {} vs {expected}", spread.lightness[position]);
        }
        // The ends go as far as black and white allow
        assert!(spread.lightness[0] < 0.5 && spread.lightness[4] > palette.lightness[4]);
        // The middle gray stays near its place; a fixed pivot moves it
        let pinned = create_grays().apply_source_transforms(&[SourceTransform::Contrast { amount: 0.5, pivot: Some(0f32) }]);
        assert!(pinned.lightness[2] > palette.lightness[2] * 1.4);
    }

    #[test]
    fn lenient_mappings_keep_what_resolves() {
        let source = create_grays();
        let target = create_palette(&[("Grayscale", &[[0, 0, 0], [128, 128, 128], [255, 255, 255]])]);
        let pairs = vec![("Gray".to_string(), "Grayscale".to_string()), ("Red".to_string(), "Crimson".to_string())];
        let stored = StoredMapping {
            pairs: pairs.clone(),
            ..Default::default()
        };
        let (mapping, problems) = PaletteMapping::create_lenient(&stored, source.get_range_set(), target.get_range_set());
        assert_eq!(problems.len(), 2, "{problems:?}");
        let mapped = source.get_mapped_indices(&mapping, &target);
        assert_eq!(&mapped[5..], &[None, None, None]);
        // Darkest to black, the lightest to white, five grays onto three
        assert_eq!(mapped[0], Some(PaletteIndex::from(0usize)));
        assert_eq!(mapped[4], Some(PaletteIndex::from(2usize)));
        assert!(PaletteMapping::create_between(&pairs, source.get_range_set(), target.get_range_set()).is_err());
    }

    #[test]
    fn spreading_takes_free_neighbours() {
        // Two sources nearest to 50 with 45 and 55 free around it
        let targets = [30f32, 45f32, 50f32, 55f32, 70f32];
        assert_eq!(spread_targets(&[49f32, 51.5], &targets, 0f32), vec![2, 2]);
        assert_eq!(spread_targets(&[49f32, 51.5], &targets, 10f32), vec![2, 3]);
        // Keeping them apart costs 2 more here, more than a reach of 1.5
        assert_eq!(spread_targets(&[49f32, 51.5], &targets, 1.5), vec![2, 2]);
        // When either way costs the same, the darker
        assert_eq!(spread_targets(&[49f32, 51f32], &targets, 10f32), vec![1, 2]);
        // Equal colors share their target at no cost
        assert_eq!(spread_targets(&[50f32, 50f32], &targets, 10f32), vec![2, 2]);
    }

    #[test]
    fn spreading_keeps_order_and_uses_every_target() {
        let sources: Vec<f32> = (0..10).map(|step| 40f32 + step as f32).collect();
        let targets = [10f32, 30f32, 45f32, 70f32, 90f32];
        let chosen = spread_targets(&sources, &targets, 100f32);
        assert!(chosen.windows(2).all(|pair| pair[0] <= pair[1]), "{chosen:?}");
        assert_eq!(chosen.iter().collect::<std::collections::BTreeSet<_>>().len(), 5, "{chosen:?}");
        // Without reach, the nearest
        assert_eq!(spread_targets(&sources, &targets, 0f32), vec![2; 10]);
    }

    #[test]
    fn spread_ranges_and_overrides_change_the_mapping() {
        let source = create_palette(&[("Gray", &[[100, 100, 100], [104, 104, 104], [200, 200, 200]])]);
        let target = create_palette(&[("Grayscale", &[[0, 0, 0], [90, 90, 90], [102, 102, 102], [115, 115, 115], [255, 255, 255]])]);
        let mut stored = StoredMapping {
            pairs: vec![("Gray".into(), "Grayscale".into())],
            ..Default::default()
        };
        let get_mapped = |stored: &StoredMapping| {
            let (mapping, problems) = PaletteMapping::create_lenient(stored, source.get_range_set(), target.get_range_set());
            let mapped: Vec<usize> = source
                .get_mapped_indices(&mapping, &target)
                .into_iter()
                .map(|index| index.unwrap().get_position())
                .collect();
            (mapped, problems)
        };
        assert_eq!(get_mapped(&stored), (vec![2, 2, 4], vec![]));
        stored.set_spread("Gray", Some(10f32));
        assert_eq!(get_mapped(&stored).0, vec![1, 2, 4]);
        stored.set_override(2, Some(3));
        stored.set_override(0, Some(2));
        assert_eq!(stored.overrides, vec![(0, 2), (2, 3)]);
        assert_eq!(get_mapped(&stored), (vec![2, 2, 3], vec![]));
        // Outside the target range, or of a color the palette lacks
        stored.overrides.push((1, 9));
        stored.overrides.push((5, 1));
        let (mapped, problems) = get_mapped(&stored);
        assert_eq!(mapped, vec![2, 2, 3]);
        assert_eq!(problems.len(), 2, "{problems:?}");
    }
}
