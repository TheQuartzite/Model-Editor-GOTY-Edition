# Malen.org

A small image editor for Linux with a familiar Paint.NET-style layout,
tuned for one job: making and editing Transport Fever 3 textures.

This is **phase 1 (the MVP)**: enough to do a whole reskin start to finish.
Open a game texture, recolour it on layers, edit its alpha, and save it back
as DDS or TGA.

## Install (Flatpak)

**Easiest:** open the latest run of the *Malen.org* workflow on GitHub
(Actions tab), download the `malen-x86_64` artifact, unzip it, then:

```sh
flatpak install --user malen.flatpak
flatpak run io.github.thequartzite.Malen
```

It then shows up in the app menu as **Malen.org**.

**Build it yourself** (one-time setup, then one command):

```sh
flatpak install --user flathub org.flatpak.Builder org.freedesktop.Sdk//25.08 org.freedesktop.Platform//25.08
malen/flatpak/build-flatpak.sh
```

The Flatpak can read and write anywhere in your home folder and on drives
under `/run/media`, so mod folders and the Steam library just work.

## What's in phase 1

| Area | What you get |
|---|---|
| Files | Open and save **DDS** (BC1, BC3, BC5, BC7, uncompressed RGBA/BGRA; mipmaps; old DX9 or DX10 header), **TGA** (32-bit, RLE on or off), PNG, JPG, BMP, and layered **OpenRaster (.ora)** that Krita and GIMP also open. Drag files onto the window to open them. |
| Saving | **DDS is the default.** Save options are remembered per format, and a DDS you opened is saved back with the compression it came with. Saves go to a temporary file first, so a failed save never damages the original. |
| Tools | Rectangle, ellipse, lasso and magic wand select (replace, add, subtract, intersect); move selected pixels; move selection; paintbrush (size, hardness, antialiasing, normal or overwrite); pencil; eraser; paint bucket (contiguous or global, tolerance); gradient (linear, reflected, radial; colour or transparency); colour picker; zoom; pan. |
| Layers | Add, delete, duplicate, merge down, reorder, hide/show, opacity, 10 blend modes, rename, import a file as a layer. |
| History | Unlimited undo. Click any step in the History panel to jump back to it. |
| Adjustments | Hue/saturation, brightness/contrast, levels (with live preview), invert, black and white. |
| Alpha and channels | Press **A** to see alpha as greyscale, and paint it directly with the normal tools. View R, G, B, A or colour-without-alpha from the status bar. In a single-channel view, painting, filling, gradients, invert, levels and brightness/contrast change only that channel. Copy, swap, invert or fill channels, put greyscale into a channel, and label channels per texture (e.g. "A = gloss"). Colour hidden under fully transparent pixels is kept, never thrown away. |
| Canvas | New image, resize and canvas size all offer power-of-two presets (256 to 8192). The status bar warns when a size isn't a power of two. Crop to selection, flip, rotate, flatten. |
| Comfort | Paint.NET-style single-letter tool keys, recent files, last folder remembered, tabs with thumbnails, pixel grid at high zoom, crash logs. |

Help > Keyboard Shortcuts lists every shortcut.

## Testing DDS in game

Nobody has documented which DDS types TF3 accepts, so the plan is to test:
save the same texture once as **BC1**, **BC3**, **BC7** and **uncompressed**
(Save As, then pick the compression), and check which load and look right in
game. Try BC3 with the old-style header first; that is what older engines
usually expect.

## If it crashes

A detailed log (with a full backtrace) is written to
`~/.var/app/io.github.thequartzite.Malen/.local/state/malen/crash-<time>.log`
(or `~/.local/state/malen/` when run outside the Flatpak). Help > About shows
the exact folder.

## Not yet (phase 2 and 3)

Text, shapes, clone stamp, recolour tool, curves, effects (blur, sharpen,
noise...), tiling preview, UV wireframe overlay from the model editor, normal
map helpers, livery palettes, batch export. Panels are fixed for now; tearing
them off into floating windows comes later. Copy and paste works inside
Malen.org; pasting images from other apps is not wired up yet.

## Developing

```sh
cd malen
cargo run            # debug build (still optimised enough to paint smoothly)
cargo test
```

Rust 1.95 or newer. Code layout:

- `document.rs` layers, blend modes and compositing
- `selection.rs`, `paint.rs`, `adjust.rs` the pixel operations
- `history.rs` undo (snapshots that share unchanged layers)
- `io/` file formats (`dds.rs`, `ora.rs`, the rest in `mod.rs`)
- `app.rs`, `panels.rs`, `canvas.rs`, `dialogs.rs` the window
