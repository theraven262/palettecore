//! Numbers: values of Number, Math, Round and Size nodes, and the node
//! settings that can read them. A setting written as a number is that
//! value; written as a node name, it is that node's number, rounded where
//! the setting holds whole numbers

use palettecore::color_palette::ScaleFactor;
use serde::{Deserialize, Serialize};

/// A numeric setting: a value, or the name of a node giving a number. A
/// setting connected in an editor keeps its value, hidden, to return to
/// when disconnected
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Num<T> {
    Value(T),
    Node(String),
    Linked { node: String, value: T },
}

impl<T: Default> Default for Num<T> {
    fn default() -> Self {
        Num::Value(T::default())
    }
}

impl<T: Clone + Default> Num<T> {
    /// The value; a setting still reading a node gives the default, which
    /// evaluation never sees since it sets every value first
    pub fn get(&self) -> T {
        match self {
            Num::Value(value) | Num::Linked { value, .. } => value.clone(),
            Num::Node(_) => T::default(),
        }
    }
}

/// A type a numeric setting holds, made from a node's number
pub trait NumberValue: Clone + Default + PartialEq {
    fn from_number(number: f64) -> Result<Self, String>;
}

impl NumberValue for f32 {
    fn from_number(number: f64) -> Result<Self, String> {
        Ok(number as f32)
    }
}

impl NumberValue for f64 {
    fn from_number(number: f64) -> Result<Self, String> {
        Ok(number)
    }
}

/// Whole numbers round to the nearest, halves away from zero
fn get_whole(number: f64) -> Result<f64, String> {
    match number.is_finite() {
        true => Ok(number.round()),
        false => Err(format!("{number} is not a number")),
    }
}

impl NumberValue for i32 {
    fn from_number(number: f64) -> Result<Self, String> {
        let whole = get_whole(number)?;
        i32::try_from(whole as i64).map_err(|_| format!("{whole} is too large"))
    }
}

impl NumberValue for i64 {
    fn from_number(number: f64) -> Result<Self, String> {
        Ok(get_whole(number)? as i64)
    }
}

impl NumberValue for u32 {
    fn from_number(number: f64) -> Result<Self, String> {
        let whole = get_whole(number)?;
        match whole >= 0f64 {
            true => Ok(whole as u32),
            false => Err(format!("{whole} is below 0")),
        }
    }
}

impl NumberValue for usize {
    fn from_number(number: f64) -> Result<Self, String> {
        let whole = get_whole(number)?;
        match whole >= 0f64 {
            true => Ok(whole as usize),
            false => Err(format!("{whole} is below 0")),
        }
    }
}

impl NumberValue for ScaleFactor {
    /// As the decimal it is written as, so 0.5 is exactly 1/2
    fn from_number(number: f64) -> Result<Self, String> {
        format!("{number}").parse()
    }
}

/// A numeric setting seen without its type, to connect and evaluate it
pub trait NumberSlot {
    /// The node it reads, if any
    fn get_node(&self) -> Option<&str>;
    fn set_node(&mut self, node: &str);
    /// Back to a value, the type's default
    fn clear(&mut self);
    /// Sets the value from a node's number
    fn set_number(&mut self, number: f64) -> Result<(), String>;
}

impl<T: NumberValue> NumberSlot for Num<T> {
    fn get_node(&self) -> Option<&str> {
        match self {
            Num::Node(node) | Num::Linked { node, .. } if !node.is_empty() => Some(node),
            _ => None,
        }
    }

    /// Reads `node`, keeping the value to return to
    fn set_node(&mut self, node: &str) {
        let node = node.to_string();
        *self = match std::mem::replace(self, Num::Node(String::new())) {
            Num::Value(value) | Num::Linked { value, .. } => Num::Linked { node, value },
            Num::Node(_) => Num::Node(node),
        };
    }

    /// Back to the value it had before reading a node, or the default
    fn clear(&mut self) {
        *self = Num::Value(self.get());
    }

    fn set_number(&mut self, number: f64) -> Result<(), String> {
        *self = Num::Value(T::from_number(number)?);
        Ok(())
    }
}

/// An optional setting, such as a fixed pivot: reading a node sets it, and
/// disconnecting a setting that was not set leaves it unset again
impl<T: NumberValue> NumberSlot for Option<Num<T>> {
    fn get_node(&self) -> Option<&str> {
        self.as_ref().and_then(|number| number.get_node())
    }

    fn set_node(&mut self, node: &str) {
        match self {
            Some(number) => number.set_node(node),
            None => *self = Some(Num::Node(node.to_string())),
        }
    }

    fn clear(&mut self) {
        match self {
            Some(Num::Node(_)) => *self = None,
            Some(number) => number.clear(),
            None => (),
        }
    }

    fn set_number(&mut self, number: f64) -> Result<(), String> {
        match self {
            Some(value) => value.set_number(number),
            None => Ok(()),
        }
    }
}

/// A setting that is not there yet, such as the position of an input
/// placed nowhere; it reads no node
pub struct Unset;

impl NumberSlot for Unset {
    fn get_node(&self) -> Option<&str> {
        None
    }

    fn set_node(&mut self, _: &str) {}

    fn clear(&mut self) {}

    fn set_number(&mut self, _: f64) -> Result<(), String> {
        Ok(())
    }
}

/// What a Math node computes from `a` and `b`
#[derive(Debug, Deserialize, Serialize, Default, Clone, Copy, PartialEq)]
pub enum MathOp {
    #[default]
    Add,
    Subtract,
    Multiply,
    Divide,
    /// The remainder of a ÷ b, never negative for a positive b: −1 mod 16
    /// is 15
    Modulo,
    Min,
    Max,
}

impl MathOp {
    pub const ALL: [MathOp; 7] = [
        MathOp::Add,
        MathOp::Subtract,
        MathOp::Multiply,
        MathOp::Divide,
        MathOp::Modulo,
        MathOp::Min,
        MathOp::Max,
    ];

    pub fn apply(&self, a: f64, b: f64) -> Result<f64, String> {
        match self {
            MathOp::Add => Ok(a + b),
            MathOp::Subtract => Ok(a - b),
            MathOp::Multiply => Ok(a * b),
            MathOp::Divide | MathOp::Modulo if b == 0f64 => Err("division by zero".to_string()),
            MathOp::Divide => Ok(a / b),
            MathOp::Modulo => Ok(a.rem_euclid(b)),
            MathOp::Min => Ok(a.min(b)),
            MathOp::Max => Ok(a.max(b)),
        }
    }

    pub fn get_name(&self) -> &'static str {
        match self {
            MathOp::Add => "add",
            MathOp::Subtract => "subtract",
            MathOp::Multiply => "multiply",
            MathOp::Divide => "divide",
            MathOp::Modulo => "modulo",
            MathOp::Min => "min",
            MathOp::Max => "max",
        }
    }
}

/// How a Round node rounds
#[derive(Debug, Deserialize, Serialize, Default, Clone, Copy, PartialEq)]
pub enum RoundMode {
    /// Halves away from zero
    #[default]
    Nearest,
    Down,
    Up,
}

impl RoundMode {
    pub fn apply(&self, number: f64) -> f64 {
        match self {
            RoundMode::Nearest => number.round(),
            RoundMode::Down => number.floor(),
            RoundMode::Up => number.ceil(),
        }
    }
}

/// Which size a Size node reads
#[derive(Debug, Deserialize, Serialize, Default, Clone, Copy, PartialEq)]
pub enum SizeAxis {
    #[default]
    Width,
    Height,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn math_and_rounding() {
        assert_eq!(MathOp::Modulo.apply(-1f64, 16f64), Ok(15f64));
        assert_eq!(MathOp::Modulo.apply(37f64, 16f64), Ok(5f64));
        assert!(MathOp::Divide.apply(1f64, 0f64).is_err());
        assert_eq!(MathOp::Min.apply(3f64, -2f64), Ok(-2f64));
        assert_eq!(RoundMode::Down.apply(-2.5), -3f64);
        assert_eq!(RoundMode::Nearest.apply(2.5), 3f64);
        assert_eq!(RoundMode::Up.apply(2.1), 3f64);
    }

    #[test]
    fn numbers_fill_settings() {
        let mut width: Num<usize> = Num::Node("w".to_string());
        assert_eq!(width.get_node(), Some("w"));
        width.set_number(12.5).unwrap();
        assert_eq!(width, Num::Value(13));
        assert!(width.set_number(-1f64).is_err());
        let mut factor: Num<ScaleFactor> = Num::Node("f".to_string());
        factor.set_number(0.5).unwrap();
        assert_eq!(factor, Num::Value("1/2".parse().unwrap()));
        let read: Num<f32> = ron::from_str("0.25").unwrap();
        assert_eq!(read, Num::Value(0.25));
        let read: Num<usize> = ron::from_str("\"length\"").unwrap();
        assert_eq!(read, Num::Node("length".to_string()));
        let read: Num<ScaleFactor> = ron::from_str("\"2/3\"").unwrap();
        assert_eq!(read, Num::Value("2/3".parse().unwrap()));
        // Connected, the value stays; disconnected, it returns
        let mut size: Num<usize> = Num::Value(64);
        size.set_node("length");
        assert_eq!(size, Num::Linked { node: "length".to_string(), value: 64 });
        assert_eq!(ron::to_string(&size).unwrap(), "(node:\"length\",value:64)");
        assert_eq!(ron::from_str::<Num<usize>>("(node: \"length\", value: 64)").unwrap(), size);
        size.clear();
        assert_eq!(size, Num::Value(64));
        let mut pivot: Option<Num<f32>> = None;
        pivot.set_node("p");
        pivot.clear();
        assert_eq!(pivot, None);
    }
}
