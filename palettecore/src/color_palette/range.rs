use serde::Deserialize;
use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::path::Path;

use crate::error::{PaletteConstructionError, PaletteRetrievalError};

/// Per-range field which can override the target range of a transform
#[derive(Debug, Clone, Copy)]
pub enum RangeField {
    DarkRange,
}

/// Selects the range a transformed pixel is quantised into
#[derive(Debug, Clone, Copy)]
pub enum RangeSelector {
    /// The range the pixel already belongs to
    Own,
    /// A fixed range, which the pixel then belongs to
    Named { range: RangeId },
    /// The range named in `selector_field` of the pixel's own range, or
    /// `fallback_range` when that range does not set it; the pixel then
    /// belongs to the selected range
    NamedOverride {
        selector_field: RangeField,
        fallback_range: RangeId,
    },
}

#[derive(Debug, Clone, Copy, Default, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub struct PaletteIndex {
    inner: u32,
}

impl PaletteIndex {
    pub fn get_position(&self) -> usize {
        self.inner as usize
    }
}

impl From<u32> for PaletteIndex {
    fn from(value: u32) -> Self {
        PaletteIndex { inner: value }
    }
}

impl From<usize> for PaletteIndex {
    fn from(value: usize) -> Self {
        PaletteIndex {
            inner: value as u32,
        }
    }
}

impl From<PaletteIndex> for usize {
    fn from(value: PaletteIndex) -> Self {
        value.inner as usize
    }
}

impl fmt::Display for PaletteIndex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.inner)
    }
}

/// Identifies a range of the RangeSet (and so the Palette) which issued it;
/// using it with another palette's ranges is a logic error
#[derive(Debug, Clone, Copy, Hash, PartialEq, Eq)]
pub struct RangeId {
    inner: u16,
}

impl RangeId {
    fn new(position: usize) -> Self {
        RangeId {
            inner: position as u16,
        }
    }
    pub(crate) fn get_position(&self) -> usize {
        self.inner as usize
    }
}

#[derive(Debug, Clone, Hash, PartialEq, Eq)]
pub struct PaletteRangeName {
    pub(crate) inner: String,
}

impl From<String> for PaletteRangeName {
    fn from(value: String) -> Self {
        PaletteRangeName { inner: value }
    }
}

impl From<&str> for PaletteRangeName {
    fn from(value: &str) -> Self {
        PaletteRangeName {
            inner: value.to_string(),
        }
    }
}

impl fmt::Display for PaletteRangeName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.inner)
    }
}

/// A range as written in a definition file
#[derive(Debug, Deserialize)]
pub struct StoredRange {
    pub(crate) name: String,
    colors: Vec<Vec<u32>>,
    darker: Option<Vec<Vec<u32>>>,
    lighter: Option<Vec<Vec<u32>>>,
    dark_name: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PaletteRange {
    name: PaletteRangeName,
    /// Colors that belong to this range
    core: Vec<PaletteIndex>,
    /// Core colors plus those allowed when extending the range towards
    /// black or white
    members: Vec<PaletteIndex>,
    /// Range used instead of the global dark range
    dark_range: Option<RangeId>,
}

/// Validated range definitions: every palette index belongs to the core
/// colors of exactly one range
#[derive(Debug, Clone)]
pub struct RangeSet {
    ranges: Vec<PaletteRange>,
    ids: HashMap<PaletteRangeName, RangeId>,
    core_of: Vec<RangeId>,
}

/// A range as an editor holds it: every index listed on its own
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RangeDefinition {
    pub name: String,
    pub core: Vec<usize>,
    pub darker: Vec<usize>,
    pub lighter: Vec<usize>,
    pub dark_name: Option<String>,
}

impl RangeDefinition {
    /// Reads a definition file without checking it, so that broken
    /// definitions can be shown and fixed; `RangeSet::load` reports the
    /// problems. Reversed spans are read the right way round and single
    /// indices as themselves
    pub fn load_all(path: &Path) -> Result<Vec<RangeDefinition>, PaletteConstructionError> {
        let expand = |spans: &[Vec<u32>]| -> Vec<usize> {
            let mut indices: Vec<usize> = spans
                .iter()
                // An empty span adds nothing
                .filter_map(|span| Some(*span.iter().min()? as usize..=*span.iter().max()? as usize))
                .flatten()
                .collect();
            indices.sort_unstable();
            indices.dedup();
            indices
        };
        Ok(RangeSet::read_stored(path)?
            .iter()
            .map(|range| RangeDefinition {
                name: range.name.clone(),
                core: expand(&range.colors),
                darker: expand(range.darker.as_deref().unwrap_or_default()),
                lighter: expand(range.lighter.as_deref().unwrap_or_default()),
                dark_name: range.dark_name.clone(),
            })
            .collect())
    }

    /// Core colors plus the darker and lighter extensions, each once
    pub fn get_members(&self) -> Vec<usize> {
        let mut members: Vec<usize> = self.core.iter().chain(&self.darker).chain(&self.lighter).copied().collect();
        members.sort_unstable();
        members.dedup();
        members
    }

    /// Writes definitions as a `.ranges` file, which `load_all` and
    /// `RangeSet::load` read back
    pub fn save_all(definitions: &[RangeDefinition], path: &Path) -> std::io::Result<()> {
        fs::write(path, RangeDefinition::create_source(definitions))
    }

    /// The text of a `.ranges` file: each range under a comment with its
    /// name, consecutive indices merged into spans
    pub fn create_source(definitions: &[RangeDefinition]) -> String {
        let quote = |text: &str| ron::to_string(text).unwrap_or_else(|_| format!("{text:?}"));
        let write_spans = |indices: &[usize]| {
            let spans: Vec<String> = get_spans(indices)
                .iter()
                .map(|span| format!("        [{}, {}]", span[0], span[1]))
                .collect();
            format!("[\n{}\n    ]", spans.join(",\n"))
        };
        let ranges: Vec<String> = definitions
            .iter()
            .map(|definition| {
                let mut fields = vec![format!("    name: {}", quote(&definition.name))];
                if let Some(dark_name) = &definition.dark_name {
                    fields.push(format!("    dark_name: Some({})", quote(dark_name)));
                }
                fields.push(format!("    colors: {}", write_spans(&definition.core)));
                if !definition.darker.is_empty() {
                    fields.push(format!("    darker: Some({})", write_spans(&definition.darker)));
                }
                if !definition.lighter.is_empty() {
                    fields.push(format!("    lighter: Some({})", write_spans(&definition.lighter)));
                }
                // A line break in a name would end the comment early
                let comment = definition.name.replace(['\n', '\r'], " ");
                format!("//{comment}\n(\n{}\n)", fields.join(",\n"))
            })
            .collect();
        format!("[\n{}]\n", ranges.join(",\n"))
    }
}

/// Sorted indices as `[first, last]` spans of consecutive indices
fn get_spans(indices: &[usize]) -> Vec<Vec<u32>> {
    let mut sorted = indices.to_vec();
    sorted.sort_unstable();
    sorted.dedup();
    let mut spans: Vec<Vec<u32>> = vec![];
    for index in sorted {
        match spans.last_mut() {
            Some(span) if span[1] as usize + 1 == index => span[1] = index as u32,
            _ => spans.push(vec![index as u32, index as u32]),
        }
    }
    spans
}

impl From<&RangeDefinition> for StoredRange {
    fn from(definition: &RangeDefinition) -> Self {
        let get_optional = |indices: &[usize]| (!indices.is_empty()).then(|| get_spans(indices));
        StoredRange {
            name: definition.name.clone(),
            colors: get_spans(&definition.core),
            darker: get_optional(&definition.darker),
            lighter: get_optional(&definition.lighter),
            dark_name: definition.dark_name.clone(),
        }
    }
}

impl RangeSet {
    pub fn load(path: &Path, palette_len: usize) -> Result<Self, PaletteConstructionError> {
        RangeSet::create_from(&RangeSet::read_stored(path)?, palette_len)
    }

    /// Checks definitions held in memory, as `load` checks a file
    pub fn create_from_definitions(
        definitions: &[RangeDefinition],
        palette_len: usize,
    ) -> Result<Self, PaletteConstructionError> {
        let stored: Vec<StoredRange> = definitions.iter().map(StoredRange::from).collect();
        RangeSet::create_from(&stored, palette_len)
    }

    fn read_stored(path: &Path) -> Result<Vec<StoredRange>, PaletteConstructionError> {
        let source = fs::read_to_string(path).map_err(|error| {
            PaletteConstructionError::DefinitionPathError {
                inner: format!("{}: {error}", path.display()),
            }
        })?;
        ron::from_str(&source).map_err(|error| PaletteConstructionError::DefinitionReadError {
            inner: format!("{}: {error}", path.display()),
        })
    }

    pub fn create_from(
        stored: &[StoredRange],
        palette_len: usize,
    ) -> Result<Self, PaletteConstructionError> {
        let mut problems = Vec::new();
        if stored.len() > u16::MAX as usize {
            problems.push(format!(
                "{} ranges defined, at most {} allowed",
                stored.len(),
                u16::MAX
            ));
            return Err(PaletteConstructionError::InvalidDefinition { problems });
        }

        let mut ids = HashMap::new();
        for (position, range) in stored.iter().enumerate() {
            if ids
                .insert(PaletteRangeName::from(range.name.as_str()), RangeId::new(position))
                .is_some()
            {
                problems.push(format!("range name \"{}\" is defined more than once", range.name));
            }
        }

        let mut owners: Vec<Vec<usize>> = vec![vec![]; palette_len];
        let mut ranges = Vec::with_capacity(stored.len());
        for (position, range) in stored.iter().enumerate() {
            let name = &range.name;
            if range.colors.is_empty() {
                problems.push(format!("range \"{name}\" has no core colors"));
            }
            let core =
                RangeSet::expand_spans(name, "colors", &range.colors, palette_len, &mut problems);
            let darker = RangeSet::expand_spans(
                name,
                "darker",
                range.darker.as_deref().unwrap_or_default(),
                palette_len,
                &mut problems,
            );
            let lighter = RangeSet::expand_spans(
                name,
                "lighter",
                range.lighter.as_deref().unwrap_or_default(),
                palette_len,
                &mut problems,
            );
            core.iter()
                .for_each(|index| owners[index.get_position()].push(position));
            darker
                .iter()
                .chain(&lighter)
                .filter(|index| core.contains(index))
                .for_each(|index| {
                    eprintln!(
                        "palettecore warning: range \"{name}\" lists index {index} as an extension of its own core colors"
                    )
                });

            let dark_range = range.dark_name.as_ref().and_then(|dark_name| {
                let found = ids
                    .get(&PaletteRangeName::from(dark_name.as_str()))
                    .copied();
                if found.is_none() {
                    problems.push(format!(
                        "range \"{name}\": dark_name \"{dark_name}\" does not name a range"
                    ));
                }
                found
            });

            let mut members = core.clone();
            members.extend(darker);
            members.extend(lighter);
            members.sort();
            members.dedup();
            ranges.push(PaletteRange {
                name: name.as_str().into(),
                core,
                members,
                dark_range,
            });
        }

        let describe_owners = |owners: &[usize]| {
            owners
                .iter()
                .map(|position| format!("\"{}\"", stored[*position].name))
                .collect::<Vec<_>>()
                .join(" and ")
        };
        let mut first = 0;
        while first < palette_len {
            let mut last = first;
            while last + 1 < palette_len && owners[last + 1] == owners[first] {
                last += 1;
            }
            let span = match first == last {
                true => format!("index {first}"),
                false => format!("indices {first}-{last}"),
            };
            match owners[first].len() {
                1 => (),
                0 => problems.push(format!("{span}: not in the core colors of any range")),
                _ => problems.push(format!(
                    "{span}: in the core colors of {}",
                    describe_owners(&owners[first])
                )),
            }
            first = last + 1;
        }

        if !problems.is_empty() {
            return Err(PaletteConstructionError::InvalidDefinition { problems });
        }
        Ok(RangeSet {
            ranges,
            ids,
            core_of: owners.iter().map(|owner| RangeId::new(owner[0])).collect(),
        })
    }

    fn expand_spans(
        range_name: &str,
        field: &str,
        spans: &[Vec<u32>],
        palette_len: usize,
        problems: &mut Vec<String>,
    ) -> Vec<PaletteIndex> {
        let mut indices = vec![];
        for span in spans {
            match span.as_slice() {
                [first, last] if first > last => problems.push(format!(
                    "range \"{range_name}\": {field} span [{first}, {last}] is reversed"
                )),
                [first, last] if *last as usize >= palette_len => problems.push(format!(
                    "range \"{range_name}\": {field} span [{first}, {last}] exceeds the palette's {palette_len} colors"
                )),
                [first, last] => indices.extend((*first..=*last).map(PaletteIndex::from)),
                _ => problems.push(format!(
                    "range \"{range_name}\": {field} span {span:?} must have exactly two indices"
                )),
            }
        }
        indices.sort();
        indices.dedup();
        indices
    }

    pub fn get_range_id(&self, name: &PaletteRangeName) -> Result<RangeId, PaletteRetrievalError> {
        self.ids
            .get(name)
            .copied()
            .ok_or_else(|| PaletteRetrievalError::Range {
                name: Some(name.clone()),
                index: None,
            })
    }

    pub fn get_range_name(&self, range: RangeId) -> &PaletteRangeName {
        &self.ranges[range.get_position()].name
    }

    /// The range whose core colors contain `index`
    pub fn get_core_range(&self, index: PaletteIndex) -> RangeId {
        self.core_of[index.get_position()]
    }

    pub fn get_core_colors(&self, range: RangeId) -> &[PaletteIndex] {
        &self.ranges[range.get_position()].core
    }

    /// Core colors plus the darker and lighter extensions
    pub fn get_member_colors(&self, range: RangeId) -> &[PaletteIndex] {
        &self.ranges[range.get_position()].members
    }

    pub fn get_dark_range(&self, range: RangeId) -> Option<RangeId> {
        self.ranges[range.get_position()].dark_range
    }

    pub fn get_range_ids(&self) -> impl Iterator<Item = RangeId> + use<> {
        (0..self.ranges.len()).map(RangeId::new)
    }

    pub fn get_range_count(&self) -> usize {
        self.ranges.len()
    }

    pub fn get_palette_len(&self) -> usize {
        self.core_of.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn validate(source: &str, palette_len: usize) -> Result<RangeSet, Vec<String>> {
        let stored: Vec<StoredRange> = ron::from_str(source).unwrap();
        RangeSet::create_from(&stored, palette_len).map_err(|error| match error {
            PaletteConstructionError::InvalidDefinition { problems } => problems,
            other => panic!("unexpected error {other:?}"),
        })
    }

    #[test]
    fn definitions_read_broken_files_leniently() {
        let path = std::env::temp_dir().join(format!("palettecore-definitions-{}.ranges", std::process::id()));
        fs::write(
            &path,
            r#"[(name: "A", colors: [[3, 0], [9], [2, 4]], darker: Some([[7, 8]]), dark_name: Some("B")),
                (name: "B", colors: [])]"#,
        )
        .unwrap();
        let definitions = RangeDefinition::load_all(&path).unwrap();
        fs::remove_file(&path).unwrap();
        assert_eq!(definitions[0].core, [0, 1, 2, 3, 4, 9]);
        assert_eq!(definitions[0].get_members(), [0, 1, 2, 3, 4, 7, 8, 9]);
        assert_eq!(definitions[0].dark_name.as_deref(), Some("B"));
        assert!(definitions[1].core.is_empty());
    }

    #[test]
    fn saved_definitions_read_back_unchanged() {
        let definitions = vec![
            RangeDefinition {
                name: "A \"quoted\"".to_string(),
                core: vec![0, 1, 2, 5, 7, 8],
                darker: vec![9],
                lighter: vec![],
                dark_name: Some("B".to_string()),
            },
            RangeDefinition {
                name: "B".to_string(),
                core: vec![3, 4, 6, 9],
                darker: vec![],
                lighter: vec![0, 1],
                dark_name: None,
            },
        ];
        let source = RangeDefinition::create_source(&definitions);
        assert!(source.contains("colors: [\n        [0, 2],\n        [5, 5],\n        [7, 8]\n    ]"));
        let path = std::env::temp_dir().join(format!("palettecore-saved-{}.ranges", std::process::id()));
        RangeDefinition::save_all(&definitions, &path).unwrap();
        let loaded = RangeDefinition::load_all(&path);
        let checked = RangeSet::load(&path, 10);
        fs::remove_file(&path).unwrap();
        assert_eq!(loaded.unwrap(), definitions);
        assert!(checked.is_ok());
        assert!(RangeSet::create_from_definitions(&definitions, 10).is_ok());
    }

    #[test]
    fn shipped_definitions_survive_saving() {
        for name in ["doom", "heretic", "hexen", "hexen2", "strife"] {
            let source = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("definitions/{name}.ranges"));
            let definitions = RangeDefinition::load_all(&source).unwrap();
            let path = std::env::temp_dir().join(format!("palettecore-{name}-{}.ranges", std::process::id()));
            RangeDefinition::save_all(&definitions, &path).unwrap();
            let read = RangeDefinition::load_all(&path);
            fs::remove_file(&path).unwrap();
            assert_eq!(read.unwrap(), definitions, "{name}");
        }
    }

    #[test]
    fn accepts_full_disjoint_cover() {
        let ranges = validate(
            r#"[(name: "A", colors: [[0, 3]], dark_name: Some("B")),
                (name: "B", colors: [[4, 7]], darker: Some([[0, 0]]))]"#,
            8,
        )
        .unwrap();
        let a = ranges.get_range_id(&"A".into()).unwrap();
        let b = ranges.get_range_id(&"B".into()).unwrap();
        assert_eq!(ranges.get_core_range(PaletteIndex::from(2u32)), a);
        assert_eq!(ranges.get_core_range(PaletteIndex::from(7u32)), b);
        assert_eq!(ranges.get_dark_range(a), Some(b));
        assert_eq!(ranges.get_member_colors(b).len(), 5);
    }

    #[test]
    fn rejects_overlap_and_gap() {
        let problems = validate(
            r#"[(name: "A", colors: [[0, 4]]), (name: "B", colors: [[3, 5]])]"#,
            8,
        )
        .unwrap_err();
        assert_eq!(
            problems,
            vec![
                "indices 3-4: in the core colors of \"A\" and \"B\"",
                "indices 6-7: not in the core colors of any range",
            ]
        );
    }

    #[test]
    fn rejects_bad_spans_names_and_references() {
        let problems = validate(
            r#"[(name: "A", colors: [[3, 0], [0, 9], [1]], dark_name: Some("Missing")),
                (name: "A", colors: [])]"#,
            4,
        )
        .unwrap_err();
        assert!(problems.contains(&"range name \"A\" is defined more than once".to_string()));
        assert!(problems.contains(&"range \"A\": colors span [3, 0] is reversed".to_string()));
        assert!(problems.iter().any(|p| p.contains("exceeds the palette's 4 colors")));
        assert!(problems.iter().any(|p| p.contains("must have exactly two indices")));
        assert!(problems.iter().any(|p| p.contains("dark_name \"Missing\"")));
        assert!(problems.contains(&"range \"A\" has no core colors".to_string()));
    }
}
