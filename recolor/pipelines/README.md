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

- `--set` fills a declared parameter, overriding a value saved in the
  pipeline. Values are paths relative to the working directory.
- `--batch input=dir` runs the pipeline once per file in `dir`, with `input` set
  to that file, in parallel. Every output path must then contain `{input}` or
  `{input_stem}`.
- `--dump node=path` also saves an intermediate node. Masks are saved as
  grayscale.
- `validate` checks the structure, parameters, range names and maps without
  processing any images.

## Editor

```
cargo run --release -p recolor-gui [-- <pipeline.ron> [--set name=value]...]
```

Starts empty, or with the given pipeline. **New…** asks where to save the
pipeline first, since the paths it uses are relative to its file; then choose
the palette image and ranges file in the header, add parameters there, and
build the graph. **Open…** opens an existing pipeline (Ctrl+N, Ctrl+O).

Shows every node's result and re-evaluates after every change; only nodes
affected by a change are recomputed. Saving the pipeline file, or an image,
map or palette it reads, in another program updates the window too.

- **Graph:** right-click the background to add a node; drag from a port to
  another to connect (dropping an optional input on nothing disconnects
  it); drag nodes to move them; Delete removes the selected node;
  double-click opens its preview. Ctrl+scroll zooms, dragging the
  background pans. The **preview pane** beside the graph shows the
  selected node.
- **Pinning:** P, a node's context menu or the Pin button keeps one node
  in the previews while you select and edit others, to watch a result
  further down while changing settings before it.
- **Inspector:** the selected node's name and settings, and whether it is
  written to a file.
- **Preview:** zoomable (Ctrl+scroll); point at a pixel to see its index,
  range and real lightness. Masks of the same size can be drawn over an
  image. **Wrap** repeats the image over the whole view to check how it
  tiles; scroll or drag to move it (the middle button while painting).
- **Painting:** select a Paint node (with nothing pinned) and open the
  Preview. Pencil (B),
  eraser (E; the right button erases with any tool), fill (G: the connected
  pixels of one range in what is shown, or of one value on the layer alone;
  Shift fills all of them), line (L), rectangle (R; Shift for the outline)
  and picker (I). With **Wrap** every tool paints across the edges. The
  brush index comes from the palette menu, grouped by range. "Show" switches between the layer
  over its reference and the result of any node of the same size, to paint
  while watching it. Strokes undo one at a time; layers are written with
  Ctrl+S.
- **Run** writes the outputs, **Batch** runs once per file of a folder.
- Ctrl+S saves (comments inside the pipeline are not kept), Ctrl+Z and
  Ctrl+Shift+Z undo and redo.

## Layout

```ron
Pipeline(
    palette: (image: "doom.png", ranges: "doom.ranges"),
    params: ["input", "out"],                  // or with values: {"input": "WALL01.png", "out": "out"}
    nodes: {
        "name": Op(...),
    },
    outputs: {
        "node": "{out}/{input_stem}.png",
        "other": (path: "x.png", format: Rgba),   // Auto (default) | Indexed | Rgba
    },
)
```

- An optional `layout: { "node": (x, y) }` section holds node positions for
  the editor. Evaluation ignores it; nodes without a position are placed
  automatically.
- Saved parameter values are defaults: relative ones are relative to the
  pipeline file, and `--set` or a batch replaces them.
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
- **Fully transparent pixels of a secondary input have no effect**, as if
  it didn't cover them: `Combine` keeps the base, amounts and `Multiply`
  leave the pixel unchanged, `RemapBy` keeps its range. This makes painted
  layers work in any slot.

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
| `Paint` | `path, kind: Image\|Mask, reference` (optional), `width, height` | a layer painted in the editor and kept in its own file (`path`, may use parameters such as `{input_stem}` for one layer per texture; a missing file is an empty layer). Image layers hold palette indices, unpainted pixels transparent; mask layers are set where painted. `reference` sets the size, `width` and `height` apply without one |
| `Fill` | `width, height, index` | image of one palette index |
| `Gradient` | `width, height, range, from, to, direction: Horizontal\|Vertical` | image in `range`, real lightness `from`→`to` (0–1) |
| **Ranges** | | |
| `Remap` | `input, map` | mapped ranges re-quantised from real lightness; unmapped ranges unchanged. `map` lists `(source, target)` range pairs, `[("Red", "Blue")]`, or is the path of a `.map` file holding such a list |
| `RemapBy` | `input, by` | every pixel moved into the range of the `by` pixel over it, re-quantised from its own real lightness; pixels `by` doesn't cover, or covers with a fully transparent pixel, are unchanged |
| **Lightness** | | |
| `Darken` | `input, amount` | L · (1 − a) |
| `Brighten` | `input, amount` | L · (1 + a) |
| `Contrast` | `input, amount, pivot` (optional) | P + (L − P) · (1 + a): more contrast for positive a, less for negative, flat at −1. The pivot P is `pivot` (0–1) or, without it, the middle lightness of each pixel's range |
| `Multiply` | `input, by, strength` (optional, default 1) | L · (1 − s · (1 − L_by / 100)): 1 is a full multiply, 0.5 half the effect, 0 none |
| `Invert` | `input` | 100 − L |
| `Noise` | `input, amount, seed` (optional, default 0) | L + 100 · a · (n − ½), where n (0–1) comes from a fixed hash of the pixel's position, its palette index and `seed`: a pixel that stays the same gets the same noise in every run and every frame of an animation. Small amounts give grain; amount 1 on a flat lightness of 0.5 gives noise over the whole 0–100, which `Dither` turns into a random dither |
| **Masks** | | |
| `StepMask` | `input, lightness` | set where real lightness < `lightness` (0–1) |
| `RangeMask` | `input, ranges: [...]` | set where the pixel belongs to one of `ranges` |
| `Dither` | `input, pattern: Bayer4\|Bayer8` (optional, default `Bayer4`), `offset: (x, y)` (optional) | set where real lightness / 100 is above an ordered-dither threshold, so the share of set pixels follows the lightness; transparent pixels are not set. The pattern is fixed to pixel positions, so results repeat exactly and tile when the image size is divisible by the pattern size (4 or 8); `offset` shifts it |
| `AlphaMask` | `input` | set where the pixel is not fully transparent |
| `Not` | `input` | inverted mask |
| `And` / `Or` | `input, with` | intersection / union |
| **Composition** | | |
| `Combine` | `base, over, mask` (optional) | `over` wherever `mask` is set (everywhere without a mask) and `over` covers the pixel |
| `SetAlpha` | `input, mask` | opaque where `mask` is set, fully transparent elsewhere; the indices are kept. Outputs with transparency are saved as RGBA |
| **Geometry** | | |
| `ScaleInt` | `input, factor` | each pixel repeated `factor`× in both directions |
| `Crop` | `input, x, y, width, height, wrap` (optional, default false) | region; must lie inside the image. With `wrap: true` it continues across the edges from the opposite side, so it can start anywhere (negative `x`, `y` too) and be larger than the image |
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
