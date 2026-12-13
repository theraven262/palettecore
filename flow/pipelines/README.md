# Pipeline files

A pipeline is a RON file describing a graph of named nodes over one palette.
Every node works on indexed data: lightness operations compute from each
pixel's *real lightness* (the unquantised result of the previous operation)
and quantise the result back into the range the pixel belongs to. Only
`Remap` moves pixels to another range.

```
pal-flow run <pipeline.ron> [--set name=value]... [--batch name=dir] [--dump node=path]...
pal-flow validate <pipeline.ron> [--set name=value]...
pal-flow remap -p <palette> -d <ranges> -r <map> -s <source dir> -t <target dir>
```

- `--set` fills a declared parameter, overriding a value saved in the
  pipeline. Values are paths relative to the working directory.
- `--batch input=dir` runs the pipeline once per file in `dir`, with `input` set
  to that file, in parallel. Every output path must then contain `{input}` or
  `{input_stem}`, or be built by text nodes from text that does. Other
  inputs, such as a mask for each texture, are found by building their paths
  from the batch file's name (see [Text](#text)).
- `--dump node=path` also saves an intermediate node. Masks are saved as
  grayscale.
- `validate` checks the structure, parameters, range names and maps without
  processing any images.

## Editor

```
cargo run --release -p pal-flow-gui [-- <pipeline.ron> [--set name=value]...]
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
  it); drag nodes to move them; Delete removes the selected nodes;
  double-click opens its preview. Ctrl+scroll zooms, dragging the
  background pans. The **preview pane** beside the graph shows the
  selected node.
- **Selecting:** click a node to select it alone; Shift- or Ctrl-click
  adds it or takes it out; Shift+drag on the background selects every node
  the box touches; Ctrl+A selects all; a click on the background clears the
  selection. Selected nodes move, collapse (C), duplicate and delete
  together; the inspector shows the one clicked last.
- **Copy and paste:** Ctrl+C or Ctrl+X puts the selected nodes on the
  clipboard as text, so they can go into another pipeline too; Ctrl+V
  pastes them at the pointer under free names. Wires between copied nodes
  follow the copies; inputs from other nodes keep reading those nodes, or
  are disconnected when the pipeline has no node of that name. Whether a
  node is written to a file is not copied.
- **Groups:** a group node has a port for each input and output of its
  group and shows its first output. Its inspector edits the settings the
  group exposes, with the same controls as the node they set. Double-click
  it (or Edit group) to enter it: the graph shows the group's nodes,
  previewed with this group node's inputs, and edits go to the group file,
  saved with the pipeline (Ctrl+S); the trail above the graph leads back
  out. Inside, add Input nodes for the group's inputs, mark outputs with
  "output of the group", and expose a node's fields under "Group
  settings". **Group…** (Ctrl+G) moves the selected nodes into a new group
  file, and Ungroup puts copies of a group's nodes back in its place.
- **Collapsing:** the triangle in a node's header, C, or its context menu
  hides the node's result, leaving its header and ports; Collapse all and
  Expand all do every node. Collapsed nodes are saved with the pipeline.
- **Pinning:** P, a node's context menu or the Pin button keeps one node
  in the previews while you select and edit others, to watch a result
  further down while changing settings before it. The pane beside the
  graph shows it; in the Preview, it is shown in a pane beside the node
  opened, so it stays in view while you paint.
- **Inspector:** the selected node's name and settings, and whether it is
  written to a file. An output path is written there or taken from a text
  node ("from a text node" beside the path).
- **Numbers and text:** number nodes (yellow ports) and text nodes (green
  ports) are small and show their value. A setting connected to one shows
  "← node" in the inspector, with × to go back to its own value.
- **Preview:** zoomable (Ctrl+scroll); point at a pixel to see its index,
  range and real lightness. Masks of the same size can be drawn over an
  image. **Wrap** repeats the image over the whole view to check how it
  tiles; scroll or drag to move it (the middle button while painting).
- **Painting:** open a Paint node in the Preview (double-click it, or
  select it and choose Preview). Pencil (B),
  eraser (E; the right button erases with any tool), fill (G: the connected
  pixels of one range in what is shown, or of one value on the layer alone;
  Shift fills all of them), line (L), rectangle (R; Shift for the outline)
  and picker (I). With **Wrap** every tool paints across the edges. The
  brush index comes from the palette menu, grouped by range. "Show" switches between the layer
  over its reference and the result of any node of the same size, to paint
  while watching it. Strokes undo one at a time; layers are written with
  Ctrl+S. A layer whose path comes from a text node is painted at the path
  that node gives now, e.g. for the batch file the parameter names.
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
        "third": (path: (node: "out_path")),       // a path built by text nodes
    },
)
```

- An optional `layout: { "node": (x, y) }` section holds node positions for
  the editor, and `collapsed: ["node", ...]` the nodes it draws collapsed.
  Evaluation ignores both; nodes without a position are placed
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
| `Load` | `path` | image, quantised to the nearest palette color; real lightness from the source pixels. A missing file gives no value, which `Fallback` can replace |
| `Fallback` | `kind: Image\|Mask\|Number\|Text, input, otherwise` | `input`, or `otherwise` where `input` has no value because a file it depends on, directly or through other nodes, is missing. Other failures are not replaced |
| `Paint` | `path, kind: Image\|Mask, reference` (optional), `width, height` | a layer painted in the editor and kept in its own file (`path`, may use parameters such as `{input_stem}` for one layer per texture; a missing file is an empty layer). Image layers hold palette indices, unpainted pixels transparent; mask layers are set where painted. `reference` sets the size, `width` and `height` apply without one |
| `Fill` | `width, height, index` (optional) | image of one palette index; fully transparent without `index`, an empty image for `Fallback` (with `AlphaMask`, an empty mask) |
| `Gradient` | `width, height, range, from, to, direction: Horizontal\|Vertical, falloff: Linear\|Circle\|CircleReversed` (optional, default `Linear`) | image in `range`, real lightness `from`→`to` (0–1) from the first pixel to the last. `Circle` follows a quarter circle, steep at `from` and flat at `to`; `CircleReversed` is flat at `from` and steep at `to` |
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
| `Scale` | `input, x, y` (optional, the same as `x` when left out) | nearest-pixel scaling by a factor per axis: `2`, `"2/3"` or `0.75`, kept as an exact fraction. Pixel (x, y) of the result is pixel (⌊x / x factor⌋, ⌊y / y factor⌋) of the input, so the sample grid starts at the top left corner; shift the input first (Crop with `wrap: true`, or Tile with `at`) to sample other pixels. Sizes round up, keeping a partly covered last cell. Older pipelines' `ScaleInt(input, factor)` reads as `Scale` |
| `Crop` | `input, x, y, width, height, wrap` (optional, default false) | region; must lie inside the image. With `wrap: true` it continues across the edges from the opposite side, so it can start anywhere (negative `x`, `y` too) and be larger than the image |
| `Tile` | `input, width, height, at` (optional) | image repeated over a new canvas, its corner at `at` |
| `Mirror` | `input, axis: Horizontal\|Vertical` | flipped left/right or top/bottom |
| `Rotate` | `input, quarter_turns` | rotated clockwise by 90° steps (negative turns rotate counter-clockwise) |
| **Numbers** | | |
| `Number` | `value` | a number |
| `Math` | `op: Add\|Subtract\|Multiply\|Divide\|Modulo\|Min\|Max, a, b` | `a op b`; `a` and `b` are numbers or number nodes. Modulo never gives a negative result for a positive `b` (−1 mod 16 = 15); dividing by zero is an error |
| `Round` | `input, mode: Nearest\|Down\|Up` (optional, default `Nearest`) | the number rounded; Nearest rounds halves away from zero |
| `Size` | `input, axis: Width\|Height` | the width or height of an image |
| **Text** | | |
| `Text` | `value` | the text with `{param}` and `{param_stem}` filled in |
| `Join` | `first, second` | `first` followed by `second` |
| `PathPart` | `input, part: Folder\|Name\|Stem\|Extension` | a part of a path: the folder, the file name, the name without extension, or the extension without its dot |
| `Slice` | `input, start` (optional, default 0), `end` (optional) | the characters from `start` up to `end` (to the end without one); negative positions count from the end, so `start: -2` gives the last two characters |
| `Split` | `input, separator, index` (optional, default 0) | piece `index` of the text cut at every `separator`; negative indices count from the end. A piece that is not there is an error |
| `Replace` | `input, from, to` | the text with every `from` replaced by `to` |
| `Format` | `input` (a number), `digits` (optional, default 0) | the number as text, rounded to a whole number (halves away from zero) with zeros in front up to `digits` digits: 4 gives `"04"` with 2, `"004"` with 3; longer numbers are never cut. At most 64 digits |
| `Parse` | `input` | the number written in the text, such as `"07"` as 7 (spaces around it are ignored); text that is not a number is an error |
| **Groups** | | |
| `Group` | `path, inputs` (optional), `settings` (optional) | the nodes of a group file used as one node; see [Groups](#groups) |
| `Input` | `kind: Image\|Mask\|Number\|Text` | in group files only: an input of the group |

## Numbers

Every numeric setting of a node (sizes, positions and `at` offsets,
amounts, lightness values, seeds, quarter turns, scale factors) takes
either a value or the name of a number node, whose number it uses:

```ron
"width": Size(input: "wall", axis: Width),
"step": Math(op: Divide, a: "width", b: 3),
"strip": Gradient(width: "step", height: 64, range: "Grayscale", from: 0.9, to: 0.2),
"placed": Combine(base: "wall", over: (node: "strip", at: ("step", 0), wrap: false)),
```

Settings holding whole numbers (sizes, positions, indices, turns) round
the number to the nearest; a size below 1 or a negative index is an error
of that node. In the editor every numeric setting has a port: a number
node connected to it overrides the value, which stays in the file
(`width: (node: "step", value: 64)`) and comes back when the node is
disconnected (× in the inspector, or the port's menu). The `amount` port
takes a number, or an image to read per pixel.
Groups can have `Input(kind: Number)` inputs, which the group node connects
to a number node or gives a value: `inputs: {"base": "wall", "length": 64}`.
`Input(kind: Text)` inputs are connected to text nodes.

## Text

Text settings (the paths of `Load` and `Paint`, the parts of `Join`, the
separator of `Split`, `from` and `to` of `Replace`, and output paths) take a
template, where `{param}` and `{param_stem}` are filled in, or a text node,
whose text they use as it is:

```ron
"name": Text(value: "{input_stem}"),                       // "tex01"
"number": Slice(input: "name", start: 3),                  // "01"
"mask_start": Join(first: "{masks}/mask", second: (node: "number")),
"mask_path": Join(first: (node: "mask_start"), second: ".png"),
"mask_file": Load(path: (node: "mask_path")),
"empty": Fill(width: 64, height: 64),
"mask_image": Fallback(kind: Image, input: "mask_file", otherwise: "empty"),
"mask": AlphaMask(input: "mask_image"),
```

Run with `--batch input=textures --set masks=some/folder`, every texture
gets the mask with its number, from another folder; textures without one get
the empty image, so nothing is combined. A path given by a text node is
relative to the pipeline file like any other. As with numbers, a setting
connected in the editor keeps its template, `path: (node: "mask_path",
value: "x.png")`, which comes back when the node is disconnected. An output
path is built the same way: `"result": (path: (node: "out_path"))`.

`Parse` and `Format` convert between text and numbers, so a number in a
name can take part in calculations, such as the number of the next frame:

```ron
"frame": Parse(input: "number"),                          // 1
"next": Math(op: Add, a: "frame", b: 1),                   // 2
"next_text": Format(input: "next", digits: 2),             // "02"
```

## Groups

A group file holds nodes that are used together as one node, in any number
of pipelines, such as a molding profile with its shadow:

```ron
Group(
    nodes: {
        "base": Input(kind: Image),
        "profile": Gradient(width: 8, height: 64, range: "Grayscale", from: 0.9, to: 0.2),
        "result": Combine(base: "base", over: (node: "profile", wrap: false)),
        "shadow": StepMask(input: "result", lightness: 0.4),
    },
    outputs: ["result", "shadow"],
    settings: {"width": ("profile", "width"), "falloff": ("profile", "falloff")},
)
```

- **Inputs** are its `Input` nodes: other nodes of the group read them by
  name, and the node using the group connects them.
- **Outputs** are the nodes it gives out. Other nodes read the first by the
  group node's name, and any of them as `group node/output`. A node can
  output by itself even when it is an input, passing it through.
- **Settings** expose fields of the group's nodes as `name: (node, field)`;
  a group node sets them as RON values, and fields it leaves out keep the
  group file's values.
- **Paths** in a group file are relative to the group file. Paths with
  parameters (`{input}`) use the pipeline's parameters.
- A group has no palette: it uses the palette of the pipeline. Groups can
  use other groups, but not themselves.

Used in a pipeline, with the path relative to the pipeline file:

```ron
"top": Group(path: "groups/molding.ron", inputs: {"base": "wall"}, settings: {"width": 16, "falloff": Circle}),
"edge": Darken(input: "top", amount: 0.3),               // the first output
"lit": Combine(base: "wall", over: "edge", mask: "top/shadow"),
```

Before evaluation each group node is replaced by copies of the group's
nodes, named `group node/node` (`top/profile`), so errors and `--dump` name
them that way; `--dump top=...` and outputs written from a group node use
its first output. Node names cannot contain `/`.

## Examples

The examples take the palette image as a parameter (`--set palette=doom.png`)
because palette images are not part of this repository.

- [remap.ron](remap.ron): the original range swap, as a batch pipeline.
- [blend.ron](blend.ron): remap, blending through a step mask, multiplying by
  another texture, pasting without wrapping, scaling.

A typo in a long-form field, such as `(form: "grime")`, is reported as "data
did not match any variant". Check the field names against this table.
