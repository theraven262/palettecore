//! Command-line helpers shared by the recolor front ends

/// Parses `name=value`
pub fn parse_pair(value: &str) -> Result<(String, String), String> {
    value
        .split_once('=')
        .map(|(name, value)| (name.to_string(), value.to_string()))
        .ok_or_else(|| format!("expected name=value, found \"{value}\""))
}

/// Parameter values are paths given relative to the working directory
pub fn make_absolute(value: &str) -> String {
    std::path::absolute(value)
        .map(|path| path.display().to_string())
        .unwrap_or_else(|_| value.to_string())
}
