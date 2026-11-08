//! Resolving a pipeline against its palette and evaluating it

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use dpal::LoadedImage;
use dpal::color_palette::{
    Amounts, ImageFormat, IndexedImage, LightnessOp, Mask, MaskType, Palette, PaletteIndex,
    PaletteMapping, PaletteRangeName, RangeId, RangeSelector,
};

use super::format::{Amount, Direction, Input, Op, Pipeline};
use super::template::expand_template;

pub enum Value {
    Image(IndexedImage),
    Mask(Mask),
}

/// A pipeline bound to one set of parameter values, with its palette
/// loaded and range names and mappings resolved
pub struct Prepared<'a> {
    pipeline: &'a Pipeline,
    base_dir: PathBuf,
    params: HashMap<String, String>,
    palette: Palette,
    mappings: HashMap<&'a str, PaletteMapping>,
    ranges: HashMap<&'a str, Vec<RangeId>>,
}

impl Pipeline {
    /// Resolves everything that can fail before evaluation; with
    /// `require_params` unset (validation), templates using parameters
    /// without values are skipped
    pub fn prepare<'a>(
        &'a self,
        base_dir: &Path,
        params: HashMap<String, String>,
        require_params: bool,
    ) -> Result<Prepared<'a>, Vec<String>> {
        let mut problems = vec![];
        if require_params {
            self.params
                .iter()
                .filter(|param| !params.contains_key(*param))
                .for_each(|param| problems.push(format!("parameter \"{param}\" is not set")));
        }
        params
            .keys()
            .filter(|param| !self.params.contains(param))
            .for_each(|param| problems.push(format!("parameter \"{param}\" is not declared")));
        if !problems.is_empty() {
            return Err(problems);
        }

        let resolve = |template: &str| expand_template(template, &params).map(|path| base_dir.join(path));
        let palette = resolve(&self.palette.image)
            .and_then(|image| {
                let ranges = resolve(&self.palette.ranges)?;
                let image = LoadedImage::load(&image).map_err(|error| error.to_string())?;
                Palette::new(image, &ranges).map_err(|error| error.to_string())
            })
            .map_err(|problem| vec![format!("palette: {problem}")])?;

        let mut mappings = HashMap::new();
        let mut ranges = HashMap::new();
        for (name, op) in &self.nodes {
            let mut resolve_ranges = |names: &[&String]| {
                let found: Vec<RangeId> = names
                    .iter()
                    .filter_map(|range| {
                        palette
                            .get_range_id(&PaletteRangeName::from(range.as_str()))
                            .map_err(|error| problems.push(format!("node \"{name}\": {error}")))
                            .ok()
                    })
                    .collect();
                ranges.insert(name.as_str(), found);
            };
            match op {
                Op::Gradient { range, .. } => resolve_ranges(&[range]),
                Op::RangeMask { ranges: names, .. } => {
                    resolve_ranges(&names.iter().collect::<Vec<_>>())
                }
                Op::Remap { map, .. } => {
                    // Validation without parameter values cannot locate templated maps
                    if !require_params && expand_template(map, &params).is_err() {
                        continue;
                    }
                    match resolve(map).and_then(|path| {
                        PaletteMapping::load_within(&path, palette.get_range_set())
                            .map_err(|error| error.to_string())
                    }) {
                        Ok(mapping) => {
                            mappings.insert(name.as_str(), mapping);
                        }
                        Err(problem) => problems.push(format!("node \"{name}\": {problem}")),
                    }
                }
                _ => (),
            }
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        Ok(Prepared {
            pipeline: self,
            base_dir: base_dir.to_path_buf(),
            params,
            palette,
            mappings,
            ranges,
        })
    }
}

impl Prepared<'_> {
    pub fn expand_path(&self, template: &str) -> Result<PathBuf, String> {
        expand_template(template, &self.params).map(|path| self.base_dir.join(path))
    }

    /// Evaluates the nodes in `order`, keeping every result
    pub fn evaluate(&self, order: &[String]) -> Result<HashMap<String, Value>, String> {
        let mut values: HashMap<String, Value> = HashMap::new();
        for name in order {
            let value = self
                .evaluate_node(name, &self.pipeline.nodes[name], &values)
                .map_err(|problem| format!("node \"{name}\": {problem}"))?;
            values.insert(name.clone(), value);
        }
        Ok(values)
    }

    /// Writes all outputs, creating missing directories
    pub fn write_outputs(&self, values: &HashMap<String, Value>) -> Result<Vec<PathBuf>, String> {
        self.pipeline
            .outputs
            .iter()
            .map(|(node, output)| {
                let path = self.expand_path(output.get_path())?;
                self.save_value(&values[node], &path, output.get_format())
                    .map_err(|problem| format!("output of \"{node}\": {problem}"))?;
                Ok(path)
            })
            .collect()
    }

    pub fn save_value(&self, value: &Value, path: &Path, format: ImageFormat) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("cannot create {}: {error}", parent.display()))?;
        }
        match value {
            Value::Image(image) => self
                .palette
                .save_image_as(image, path, format)
                .map(|_| ())
                .map_err(|error| error.to_string()),
            Value::Mask(mask) => mask.save(path).map_err(|error| error.to_string()),
        }
    }

    fn evaluate_node(
        &self,
        name: &str,
        op: &Op,
        values: &HashMap<String, Value>,
    ) -> Result<Value, String> {
        let get_image = |node: &str| match &values[node] {
            Value::Image(image) => image,
            Value::Mask(_) => unreachable!("kinds are checked before evaluation"),
        };
        let get_mask = |node: &str| match &values[node] {
            Value::Mask(mask) => mask,
            Value::Image(_) => unreachable!("kinds are checked before evaluation"),
        };
        let palette = &self.palette;
        let shift_lightness = |input: &str, op: LightnessOp, amounts: Amounts| {
            palette
                .apply_lightness(get_image(input), op, &amounts, RangeSelector::Own)
                .map(Value::Image)
                .map_err(|error| error.to_string())
        };
        let get_amounts = |input: &str, amount: &Amount| match amount {
            Amount::Constant(amount) => Amounts::Constant(*amount),
            Amount::From { from, scale } => {
                let image = get_image(input);
                Amounts::create_from_image(
                    get_image(from.get_node()),
                    image.get_width(),
                    image.get_height(),
                    from.get_placement(),
                    *scale,
                )
            }
        };
        let place_mask = |mask: &Input, width: usize, height: usize| {
            get_mask(mask.get_node()).place(width, height, mask.get_placement())
        };
        let check_size = |width: usize, height: usize| match width > 0 && height > 0 {
            true => Ok(()),
            false => Err(format!("size {width}x{height} must be at least 1x1")),
        };
        let wrap_error = |error: dpal::color_palette::PaletteError| error.to_string();

        Ok(match op {
            Op::Load { path } => {
                let path = self.expand_path(path)?;
                Value::Image(palette.quantise_image(&LoadedImage::load(&path).map_err(wrap_error)?))
            }
            Op::Fill {
                width,
                height,
                index,
            } => {
                check_size(*width, *height)?;
                Value::Image(
                    palette
                        .create_filled_image(*width, *height, PaletteIndex::from(*index))
                        .map_err(wrap_error)?,
                )
            }
            Op::Gradient {
                width,
                height,
                from,
                to,
                direction,
                ..
            } => {
                check_size(*width, *height)?;
                let get_progress = |position: usize, length: usize| match length {
                    1 => 0f32,
                    _ => position as f32 / (length - 1) as f32,
                };
                Value::Image(palette.create_lightness_image(
                    *width,
                    *height,
                    self.ranges[name][0],
                    |x, y| {
                        let progress = match direction {
                            Direction::Horizontal => get_progress(x, *width),
                            Direction::Vertical => get_progress(y, *height),
                        };
                        (from + (to - from) * progress) * 100f32
                    },
                ))
            }
            Op::Remap { input, .. } => {
                Value::Image(palette.remap_image(get_image(input), &self.mappings[name]))
            }
            Op::RemapBy { input, by } => Value::Image(palette.remap_image_by(
                get_image(input),
                get_image(by.get_node()),
                by.get_placement(),
            )),
            Op::Darken { input, amount } => {
                shift_lightness(input, LightnessOp::Darken, get_amounts(input, amount))?
            }
            Op::Brighten { input, amount } => {
                shift_lightness(input, LightnessOp::Brighten, get_amounts(input, amount))?
            }
            Op::Multiply {
                input,
                by,
                strength,
            } => {
                // Factor 1 − s · (1 − L_by/100): reading `by` with scale s
                // gives s · L_by/100, so 1 − s is added
                let amounts = match get_amounts(
                    input,
                    &Amount::From {
                        from: by.clone(),
                        scale: *strength,
                    },
                ) {
                    Amounts::PerPixel {
                        width,
                        height,
                        values,
                    } => Amounts::PerPixel {
                        width,
                        height,
                        values: values
                            .into_iter()
                            .map(|value| value.map(|value| value + 1f32 - strength))
                            .collect(),
                    },
                    constant => constant,
                };
                shift_lightness(input, LightnessOp::Multiply, amounts)?
            }
            Op::Invert { input } => {
                shift_lightness(input, LightnessOp::Invert, Amounts::Constant(0f32))?
            }
            Op::StepMask { input, lightness } => {
                Value::Mask(get_image(input).make_mask(MaskType::Step {
                    lightness: *lightness,
                }))
            }
            Op::RangeMask { input, .. } => {
                Value::Mask(get_image(input).make_range_mask(&self.ranges[name]))
            }
            Op::Not { input } => Value::Mask(get_mask(input).clone().invert()),
            Op::And { input, with } => Value::Mask(
                get_mask(input)
                    .clone()
                    .intersect(get_mask(with.get_node()), with.get_placement()),
            ),
            Op::Or { input, with } => Value::Mask(
                get_mask(input)
                    .clone()
                    .unite(get_mask(with.get_node()), with.get_placement()),
            ),
            Op::Combine { base, over, mask } => {
                let base = get_image(base);
                let (width, height) = (base.get_width(), base.get_height());
                let mask = match mask {
                    Some(mask) => place_mask(mask, width, height),
                    None => Mask::create_filled(width, height, true),
                };
                Value::Image(
                    base.clone()
                        .combine_at(get_image(over.get_node()), over.get_placement(), &mask)
                        .map_err(wrap_error)?,
                )
            }
            Op::ScaleInt { input, factor } => {
                Value::Image(get_image(input).scale_int(*factor).map_err(wrap_error)?)
            }
            Op::Crop {
                input,
                x,
                y,
                width,
                height,
            } => Value::Image(
                get_image(input)
                    .crop(*x, *y, *width, *height)
                    .map_err(wrap_error)?,
            ),
            Op::Tile {
                input,
                width,
                height,
                at,
            } => Value::Image(
                get_image(input)
                    .tile(*width, *height, at.0, at.1)
                    .map_err(wrap_error)?,
            ),
            Op::Mirror { input, axis } => Value::Image(get_image(input).mirror((*axis).into())),
            Op::Rotate {
                input,
                quarter_turns,
            } => Value::Image(get_image(input).rotate(*quarter_turns)),
        })
    }
}
