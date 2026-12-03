# XoExtractor Lite

A command-line tool that turns Crossout's item pictures and interface images into PNG files, straight from the
game's own files. Use it instead of taking screenshots in the game and cropping them. It only reads the game's files
and never changes them.

What it makes:

- **item pictures**: drawn from each part's 3D model, the way the game draws them on its item cards;
- **portraits**, **banners** and **emblems** (the stamps on profile banners);
- **patches** (the medals awarded during battles);
- **icons**: weapon, module and perk icons.

## Download

Ready-built programs for Windows and Linux are on the [releases page](https://github.com/vamp-xo/XoExtractor-Lite/releases).
To build it yourself, install Rust (stable) and run `cargo build --release`. The program is then at
`target/release/xoextractor-lite` (`.exe` on Windows).

## Commands

`--game` takes the game's install folder or its `data` folder.

### images

Writes the game's portraits, banners, emblems, patches or icons as PNG, each named after its sprite in the game.

```
xoextractor-lite images --game <install> --kind <kind> --out <folder> [--filter <text>] [--size 128]
```

| `--kind` | what | size |
|---|---|---|
| `portraits` | player portraits | 400 × 400 |
| `banners` | profile banner backgrounds | 720 × 160, plus a 160 × 160 crop named `…_1` |
| `emblems` | the stamps laid on profile banners | 720 × 160, plus a 160 × 160 crop named `…_1` |
| `patches` | the medals awarded during battles | 250 × 250 |
| `icons` | weapon, module and perk icons | `--size` px on the longer side |

- `--filter` keeps only the names that contain the text (case is ignored), for example `--filter machinegun`.
- Icons are drawn from the game's vector files, so any size works. They are white, as stored; the game colours them
  in its interface.

### pictures

Draws the item picture of each part from its 3D model, the way the game draws it, and writes `<id>.png` with a
transparent background:

- the camera and placement come from `gamedata/screenshot_settings.xml`;
- the light comes from the light probe of the map `levels/maps/screenshot`;
- then the game's tone curve is applied.

```
xoextractor-lite pictures --game <install> --parts <parts.tsv> --out <folder> [--size 240] [--gain 6.5] [--software]
```

The parts list is a tab-separated file with a header row:

| column | |
|---|---|
| `id` | the part's id, used as the file name |
| `model` | the model's path without extension, e.g. `models/weapons/heavygun_zis3/heavygun_zis3` |
| `editor_type` | optional; `wheel` turns the model half round, as the game does for wheels |
| `preview_emissive_intensity` | optional, 0 to 1; lights the glowing pieces |

The options:

- `--size` sets the picture size in pixels (the game's cards use 240).
- `--gain` scales the map's stored light. 6.5 was fitted to the game's own pictures, not read from the game.
- `--software` draws on the system's software renderer instead of the graphics card, which leaves the card to a
  running game.

**Known gaps:**

- glass gets no strong reflections;
- decals are not drawn;
- parts made of several models show only their main model.

## Game files

Game files and anything made from them must never be committed to this repository. The tests use only small
made-up data (`cargo test`).

## Licence

MIT: see [LICENSE](LICENSE). The game's files and everything drawn from them belong to their owners.
