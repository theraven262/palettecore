# palettecore

Tools for making palettes, colour tables and textures for games with
256-colour graphics, such as Doom, Heretic, Hexen, Strife and Hexen 2.

## Why these tools exist

In these games an image does not store colours. Each pixel stores a
number, an **index**, that points into a list of 256 colours, the
**palette**. The game looks every pixel's colour up in the palette as it
draws.

This makes everyday edits awkward. To darken a pixel you cannot just make
its colour darker: you have to find another colour in the palette that
looks like a darker version of it. Doing that by hand across hundreds of
textures is slow, and picking the nearest colour automatically often jumps
to the wrong one. A dark brown can turn into a dark green just because the
green happens to be closer.

palettecore solves this by knowing which colours belong together.

## Ranges

A palette is usually built from **ranges**: runs of shades of one colour,
from dark to light. Doom's palette has a range of browns, a range of
greens, a range of grays, and so on.

palettecore keeps a short file that names these ranges and lists which
colours belong to each one. With it, the tools can make every change stay
inside the right range: a darkened brown stays brown, just darker.

Range definitions for Doom, Heretic, Hexen, Strife and Hexen 2 come with
the project, in [palettecore/definitions](palettecore/definitions). You
can also make your own with shade, described below.

To judge "darker" and "lighter", the tools measure how light a colour
looks to the eye rather than how light it is numerically. This keeps
shades of different colours comparable.

## The tools

Each tool is a command starting with `pal-`. Most of them come as a
command-line program and a graphical one.

| Tool | What it does |
|---|---|
| **shade** (`pal-shade`) | Edit a palette and its ranges. Adjust colours step by step, preview the result on your textures, and export the extra palettes the games use for effects like taking damage or picking up items. |
| **flow** (`pal-flow`, `pal-flow-gui`) | Make and change textures with a node graph: recolour, darken, add grime, blend images, paint masks. A graph can be run again on many textures at once. |
| **prism** (`pal-prism`, `pal-prism-gui`) | Move textures from one game's palette to another's, range by range, for example Hexen 2 textures into Doom. |
| **fade** (`pal-fade`, `pal-fade-gui`) | Make the colour table a game uses to darken things in the distance and in dim light (Doom's COLORMAP), with optional fog. |
| **check** (`pal-check`) | Check range definitions and mapping files for mistakes. |

Every graphical tool can also be started with no arguments and its files
opened from the window.

## Installing

You need Rust, from [rustup.rs](https://rustup.rs). Then, in this folder:

- Linux and macOS: `./install.sh`
- Windows: run `install.cmd`

This installs every tool into cargo's command folder (usually
`~/.cargo/bin`). Arguments are passed on to `cargo install`, so
`./install.sh --force` reinstalls over an older version.

To install one tool only, give its folder:

```sh
cargo install --locked --path shade
```

The folders are `shade`, `flow`, `flow/gui`, `prism`, `prism/gui`,
`fade`, `fade/gui` and `palettecore` (for `pal-check`).

## Getting started

The project does not include any game's palette or textures. Export your
game's palette as an image (a 16×16 grid of colours, for example) and
pair it with the matching range definitions:

```sh
pal-shade --palette doom-palette.png --ranges palettecore/definitions/doom.ranges
```

Add `--preview` with a texture or a folder of them to see your edits on
real graphics.

Further examples ship with the tools:

- [fade/settings](fade/settings): colour table settings for each game.
- [prism/mappings](prism/mappings): mappings from Hexen 2 to the other
  games.
- [flow/pipelines](flow/pipelines): example node graphs, with a
  [README](flow/pipelines/README.md) describing the format and the editor.

## Licence

palettecore is free software under the GNU General Public License,
version 3 or later. See [LICENSE](LICENSE).
