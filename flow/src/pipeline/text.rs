//! Text: values of Text, Join, PathPart, Slice, Split and Replace nodes,
//! and the settings that can read them, such as the paths of Load and Paint.
//! A text setting written as text is a template (`{param}` placeholders are
//! filled in); connected to a node, it is that node's text as it is

use std::path::Path;

use serde::{Deserialize, Serialize};

/// A text setting: a template, or a text node. A setting connected in an
/// editor keeps its template, hidden, to return to when disconnected
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Txt {
    Value(String),
    Linked {
        node: String,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        value: String,
    },
}

impl Default for Txt {
    fn default() -> Self {
        Txt::Value(String::new())
    }
}

impl From<&str> for Txt {
    fn from(value: &str) -> Self {
        Txt::Value(value.to_string())
    }
}

impl Txt {
    /// The node it reads, if any
    pub fn get_node(&self) -> Option<&str> {
        match self {
            Txt::Linked { node, .. } if !node.is_empty() => Some(node),
            _ => None,
        }
    }

    /// The template written in the setting, also while a node overrides it
    pub fn get_template(&self) -> &str {
        match self {
            Txt::Value(value) | Txt::Linked { value, .. } => value,
        }
    }

    pub fn get_template_mut(&mut self) -> &mut String {
        match self {
            Txt::Value(value) | Txt::Linked { value, .. } => value,
        }
    }

    /// The template in use: none while a node gives the text
    pub fn get_active_template(&self) -> Option<&str> {
        match self.get_node() {
            Some(_) => None,
            None => Some(self.get_template()),
        }
    }

    /// Reads `node`, keeping the template to return to
    pub fn set_node(&mut self, node: &str) {
        let value = std::mem::take(self.get_template_mut());
        *self = Txt::Linked {
            node: node.to_string(),
            value,
        };
    }

    /// Back to the template it had before reading a node
    pub fn clear(&mut self) {
        *self = Txt::Value(std::mem::take(self.get_template_mut()));
    }
}

/// Which part of a path a PathPart node gives
#[derive(Debug, Deserialize, Serialize, Default, Clone, Copy, PartialEq)]
pub enum PathPartKind {
    /// Everything before the file name, without the last separator
    Folder,
    /// The file name with its extension
    Name,
    /// The file name without its extension
    #[default]
    Stem,
    /// The extension, without the dot
    Extension,
}

impl PathPartKind {
    pub const ALL: [PathPartKind; 4] = [PathPartKind::Folder, PathPartKind::Name, PathPartKind::Stem, PathPartKind::Extension];

    pub fn apply(&self, path: &str) -> String {
        let path = Path::new(path);
        let part = match self {
            PathPartKind::Folder => path.parent().map(|parent| parent.as_os_str()),
            PathPartKind::Name => path.file_name(),
            PathPartKind::Stem => path.file_stem(),
            PathPartKind::Extension => path.extension(),
        };
        part.map(|part| part.to_string_lossy().into_owned()).unwrap_or_default()
    }

    pub fn get_name(&self) -> &'static str {
        match self {
            PathPartKind::Folder => "folder",
            PathPartKind::Name => "name",
            PathPartKind::Stem => "stem",
            PathPartKind::Extension => "extension",
        }
    }
}

/// A position counted from the start, or from the end when negative, as
/// an index into `length` characters, clamped to 0..=length
fn get_position(position: i64, length: usize) -> usize {
    match position < 0 {
        true => length.saturating_sub(position.unsigned_abs() as usize),
        false => (position as usize).min(length),
    }
}

/// The characters from `start` up to `end` (to the end without one);
/// negative positions count from the end, positions past either end stop
/// there
pub fn slice_text(text: &str, start: i64, end: Option<i64>) -> String {
    let characters: Vec<char> = text.chars().collect();
    let start = get_position(start, characters.len());
    let end = end.map_or(characters.len(), |end| get_position(end, characters.len()));
    match start < end {
        true => characters[start..end].iter().collect(),
        false => String::new(),
    }
}

/// Piece `index` of `text` cut at every `separator`; negative indices
/// count from the end
pub fn split_text(text: &str, separator: &str, index: i64) -> Result<String, String> {
    if separator.is_empty() {
        return Err("the separator is empty".to_string());
    }
    let pieces: Vec<&str> = text.split(separator).collect();
    let position = match index < 0 {
        true => pieces.len().checked_sub(index.unsigned_abs() as usize),
        false => Some(index as usize).filter(|position| *position < pieces.len()),
    };
    match position {
        Some(position) => Ok(pieces[position].to_string()),
        None => Err(format!(
            "\"{text}\" has {} pieces separated by \"{separator}\", so there is no piece {index}",
            pieces.len()
        )),
    }
}

pub fn replace_text(text: &str, from: &str, to: &str) -> Result<String, String> {
    match from.is_empty() {
        true => Err("the text to replace is empty".to_string()),
        false => Ok(text.replace(from, to)),
    }
}

/// `number` rounded to a whole number (halves away from zero), with zeros
/// in front up to `digits` digits; the sign does not count as a digit
pub fn format_number(number: f64, digits: usize) -> Result<String, String> {
    if digits > 64 {
        return Err(format!("{digits} digits are more than the 64 a number can be padded to"));
    }
    let whole = number.round();
    if !whole.is_finite() || whole.abs() >= 1e18 {
        return Err(format!("{number} is too large to write as text"));
    }
    let whole = whole as i64;
    let sign = if whole < 0 { "-" } else { "" };
    Ok(format!("{sign}{:0digits$}", whole.unsigned_abs()))
}

/// The number written in `text`, ignoring spaces around it
pub fn parse_number(text: &str) -> Result<f64, String> {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())
        .ok_or_else(|| format!("\"{text}\" is not a number"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_operations() {
        assert_eq!(slice_text("tex01", 3, None), "01");
        assert_eq!(slice_text("tex01", -2, None), "01");
        assert_eq!(slice_text("tex01", 0, Some(-2)), "tex");
        assert_eq!(slice_text("tex01", 1, Some(100)), "ex01");
        assert_eq!(slice_text("tex01", 4, Some(2)), "");
        assert_eq!(slice_text("čšž", 1, None), "šž");
        assert_eq!(split_text("wall_brick_01", "_", 1).unwrap(), "brick");
        assert_eq!(split_text("wall_brick_01", "_", -1).unwrap(), "01");
        assert!(split_text("wall_brick_01", "_", 3).is_err());
        assert!(split_text("wall_brick_01", "_", -4).is_err());
        assert!(split_text("wall", "", 0).is_err());
        assert_eq!(replace_text("tex01", "tex", "mask").unwrap(), "mask01");
        assert!(replace_text("tex01", "", "mask").is_err());
        assert_eq!(PathPartKind::Folder.apply("a/b/tex01.png"), "a/b");
        assert_eq!(PathPartKind::Name.apply("a/b/tex01.png"), "tex01.png");
        assert_eq!(PathPartKind::Stem.apply("a/b/tex01.png"), "tex01");
        assert_eq!(PathPartKind::Extension.apply("a/b/tex01.png"), "png");
        assert_eq!(PathPartKind::Extension.apply("tex01"), "");
        assert_eq!(format_number(4f64, 2).unwrap(), "04");
        assert_eq!(format_number(4f64, 3).unwrap(), "004");
        assert_eq!(format_number(123f64, 2).unwrap(), "123");
        assert_eq!(format_number(2.5, 0).unwrap(), "3");
        assert_eq!(format_number(-4f64, 2).unwrap(), "-04");
        assert_eq!(format_number(0f64, 0).unwrap(), "0");
        assert!(format_number(1e30, 2).is_err());
        assert!(format_number(1f64, 65).is_err());
        assert_eq!(parse_number("07").unwrap(), 7f64);
        assert_eq!(parse_number(" -1.5 ").unwrap(), -1.5);
        assert!(parse_number("tex").is_err());
        assert!(parse_number("inf").is_err());
        assert!(parse_number("").is_err());
    }

    #[test]
    fn text_settings_read_templates_or_nodes() {
        let read: Txt = ron::from_str("\"{input}\"").unwrap();
        assert_eq!(read, Txt::Value("{input}".to_string()));
        let mut path = read.clone();
        path.set_node("name");
        assert_eq!(path.get_node(), Some("name"));
        assert_eq!(path.get_active_template(), None);
        assert_eq!(ron::to_string(&path).unwrap(), "(node:\"name\",value:\"{input}\")");
        let read: Txt = ron::from_str("(node: \"name\")").unwrap();
        assert_eq!(read.get_node(), Some("name"));
        path.clear();
        assert_eq!(path, Txt::Value("{input}".to_string()));
    }
}
