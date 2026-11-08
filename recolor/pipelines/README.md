# Pipeline files

A pipeline is a RON file describing a graph of named nodes over one palette.
Every node works on indexed data: lightness operations compute from each
pixel's *real lightness* (the unquantised result of the previous operation)
and quantise the result back into the range the pixel belongs to. Only
`Remap` moves pixels to another range.

```
recolor run <pipeline.ron> [--set name=value]... [--batch name=dir] [--dump node=path]...
recolor validate <pipeline.ron> [--set name=value]...
recolor remap -p <palette> -d <ranges> -r <map> -s <source dir> -t <target dir>
```

- `--set` fills a declared parameter. Values are paths relative to the working
  directory.
- `--batch input=dir` runs the pipeline once per file in `dir`, with `input` set
  to that file, in parallel. Every output path must then contain `{input}` or
  `{input_stem}`.
- `--dump node=path` also saves an intermediate node. Masks are saved as
  grayscale.
- `validate` checks the structure, parameters, range names and maps without
  processing any images.

## Live viewer

```
cargo run --release -p recolor-gui -- <pipeline.ron> [--set name=value]...
```

Shows every node's result and re-evaluates whenever the pipeline file, or an
image, map or palette it reads, is saved. Only nodes affected by a change are
recomputed. Parameters can be edited in the window. Point at a pixel to see
its index, range and real lightness; masks of the same size can be drawn over
an image.

## Layout

```ron
Pipeline(
    palette: (image: "doom.png", ranges: "doom.ranges"),
    params: ["input", "out"],
    nodes: {
        "name": Op(...),
    },
    outputs: {
        "node": "{out}/{input_stem}.png",
        "other": (path: "x.png", format: Rgba),   // Auto (default) | Indexed | Rgba
    },
)
```

- Paths are relative to the pipeline file and may use `{param}` and
  `{param_stem}` (the file name without directory or extension).
- Only nodes needed by outputs or dumps are evaluated. Unused nodes produce a
  warning.
- Output directories are created as needed.
- **Output format.** `Auto` writes a paletted PNG, which keeps the indices
  exactly and is several times smaller, unless the image has transparency.
  Then it writes RGBA.
- **Optional fields** take a bare value; no `Some(...)` is needed.

## Inputs and placement

- The **primary input** (`input`, `base`) decides the output size.
- **Secondary inputs** (`by`, `over`, `mask`, `with`, `from`) may have any
  size. They are placed on the primary input at (0, 0) and **wrap** (tile) by
  default.
- A secondary input is a node name, or a node with a placement:

```ron
by: "grime"
by: (node: "grime", at: (8, -4))              // shifted, still wrapping
over: (node: "decal", at: (16, 16), wrap: false)
```

- With `wrap: false`, pixels the secondary input doesn't cover are left
  untouched. They're also unmasked, or unchanged for lightness operations.

## Amounts

Some lightness operations take an `amount`. It's either a constant or read per
pixel from another image's real lightness:

```ron
amount: 0.25
amount: (from: "grime")                        // a = L_grime / 100
amount: (from: (node: "grime", at: (4, 4)), scale: 0.5)   // a = 0.5 · L_grime / 100
```

Real lightness is about 0–100 and **unclamped**: brightening past the top of a
range shows the range's lightest color, but keeps the computed value for later
operations.

## Nodes

| Node | Fields | Result |
|---|---|---|
| **Sources** | | |
| `Load` | `path` | image, quantised to the nearest palette color; real lightness from the source pixels |
| `Fill` | `width, height, index` | image of one palette index |
| `Gradient` | `width, height, range, from, to, direction: Horizontal\|Vertical` | image in `range`, real lightness `from`→`to` (0–1) |
| **Ranges** | | |
| `Remap` | `input, map` | mapped ranges re-quantised from real lightness; unmapped ranges unchanged |
| `RemapBy` | `input, by` | every pixel moved into the range of the `by` pixel over it, re-quantised from its own real lightness; pixels `by` doesn't cover, or covers with a fully transparent pixel, are unchanged |
| **Lightness** | | |
| `Darken` | `input, amount` | L · (1 − a) |
| `Brighten` | `input, amount` | L · (1 + a) |
| `Multiply` | `input, by, strength` (optional, default 1) | L · (1 − s · (1 − L_by / 100)): 1 is a full multiply, 0.5 half the effect, 0 none |
| `Invert` | `input` | 100 − L |
| **Masks** | | |
| `StepMask` | `input, lightness` | set where real lightness < `lightness` (0–1) |
| `RangeMask` | `input, ranges: [...]` | set where the pixel belongs to one of `ranges` |
| `Not` | `input` | inverted mask |
| `And` / `Or` | `input, with` | intersection / union |
| **Composition** | | |
| `Combine` | `base, over, mask` (optional) | `over` wherever `mask` is set (everywhere without a mask) and `over` covers the pixel |
| **Geometry** | | |
| `ScaleInt` | `input, factor` | each pixel repeated `factor`× in both directions |
| `Crop` | `input, x, y, width, height` | region; must lie inside the image |
| `Tile` | `input, width, height, at` (optional) | image repeated over a new canvas, its corner at `at` |
| `Mirror` | `input, axis: Horizontal\|Vertical` | flipped left/right or top/bottom |
| `Rotate` | `input, quarter_turns` | rotated clockwise by 90° steps (negative turns rotate counter-clockwise) |

## Examples

The examples take the palette image as a parameter (`--set palette=doom.png`)
because palette images are not part of this repository.

- [remap.ron](remap.ron): the original recolor, as a batch pipeline.
- [blend.ron](blend.ron): remap, blending through a step mask, multiplying by
  another texture, pasting without wrapping, scaling.

A typo in a long-form field, such as `(form: "grime")`, is reported as "data
did not match any variant". Check the field names against this table.
