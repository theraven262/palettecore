//! `{param}` and `{param_stem}` substitution in pipeline paths

use std::collections::HashMap;
use std::path::Path;

/// Names referenced by `{...}` in `template`, in order
pub fn get_template_keys(template: &str) -> Result<Vec<&str>, String> {
    let mut keys = vec![];
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        let end = rest[start..]
            .find('}')
            .ok_or_else(|| format!("unclosed '{{' in \"{template}\""))?;
        keys.push(&rest[start + 1..start + end]);
        rest = &rest[start + end + 1..];
    }
    Ok(keys)
}

/// The declared parameter a key refers to: `name` or `name_stem`
pub fn get_param_of_key<'a>(key: &'a str, declared: &[String]) -> Option<&'a str> {
    match declared.iter().any(|param| param == key) {
        true => Some(key),
        false => key
            .strip_suffix("_stem")
            .filter(|base| declared.iter().any(|param| param == base)),
    }
}

pub fn expand_template(template: &str, params: &HashMap<String, String>) -> Result<String, String> {
    let mut expanded = String::new();
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        let end = rest[start..]
            .find('}')
            .ok_or_else(|| format!("unclosed '{{' in \"{template}\""))?;
        let key = &rest[start + 1..start + end];
        let value = match (params.get(key), key.strip_suffix("_stem")) {
            (Some(value), _) => value.clone(),
            (None, Some(base)) if params.contains_key(base) => Path::new(&params[base])
                .file_stem()
                .map(|stem| stem.to_string_lossy().into_owned())
                .unwrap_or_default(),
            _ => return Err(format!("parameter {{{key}}} is not set")),
        };
        expanded.push_str(&rest[..start]);
        expanded.push_str(&value);
        rest = &rest[start + end + 1..];
    }
    expanded.push_str(rest);
    Ok(expanded)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expands_params_and_stems() {
        let params = HashMap::from([("input".to_string(), "/a/b/WALL01.png".to_string())]);
        assert_eq!(
            expand_template("out/{input_stem}_2x.png", &params).unwrap(),
            "out/WALL01_2x.png"
        );
        assert_eq!(expand_template("{input}", &params).unwrap(), "/a/b/WALL01.png");
        assert!(expand_template("{other}", &params).is_err());
        assert_eq!(get_template_keys("{a}/{b_stem}.png").unwrap(), vec!["a", "b_stem"]);
        let declared = vec!["b".to_string()];
        assert_eq!(get_param_of_key("b_stem", &declared), Some("b"));
        assert_eq!(get_param_of_key("c", &declared), None);
    }
}
