# Malen.org

A small image editor for Linux and Windows with a familiar Paint.NET-style layout,
tuned for one job: making and editing Transport Fever 3 textures.

Enough to do a whole reskin start to finish: open a game texture, recolour it on layers, edit its alpha, and save it back
as DDS or TGA.

![Malen.org with a texture and its model in the Wrapped View](docs/screenshots/wrapped-view.png)

## Install (AppImage)

Download the `.AppImage` from the
[Releases page](https://github.com/TheQuartzite/Model-Editor-GOTY-Edition/releases?q=malen&expanded=true),
make it executable (`chmod +x`) and run it, or open it with Gear Lever. It updates
itself after that.

## Install (Flatpak)

**Ready-made:** open the latest run of the *Malen.org* workflow on GitHub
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

## Windows

Download `Malen.org.exe` from the Releases page and run it; see the
[main README](../README.md#download) for the first start. Crash logs go to
`%LOCALAPPDATA%\malen`. To build it yourself: `packaging/windows/build-exe.sh malen`
in Git Bash.

## First start

The first start after installing plays a short animation (any key or click skips it),
then lists the folders the Mods list uses and the main shortcuts, and offers a tour of
the window. Updates don't show it. The Help menu shows both again.

## Discord

*File › Settings* can show Malen on your Discord profile. It is off until you switch it on,
and then you choose what is shown: what you're doing, the names of the file and mod (off
until you tick it), the time, and a button to the GitHub page.

## What it does

| Area | What you get |
|---|---|
| Files | Open and save **DDS** (BC1, BC3, BC5, BC7, uncompressed RGBA/BGRA; mipmaps; old DX9 or DX10 header), **TGA** (32-bit, RLE on or off), PNG, JPG, BMP, and layered **OpenRaster (.ora)** that Krita and GIMP also open. Drag files onto the window to open them. |
| Saving | **DDS is the default.** Save options are remembered per format, and a DDS you opened is saved back with the compression it came with. Saves go to a temporary file first, so a failed save never damages the original. |
| Tools | Rectangle, ellipse, lasso and magic wand select (replace, add, subtract, intersect); move, resize and rotate pixels (below); move selection; paintbrush (size, hardness, antialiasing, normal or overwrite); pencil; eraser; paint bucket (contiguous or global, tolerance); gradient (linear, reflected, radial; colour or transparency); colour picker; zoom; pan; shapes (below). |
| Shapes (O) | Rectangle, rounded rectangle, ellipse, triangle, right triangle, diamond, pentagon, hexagon, star, line, arrow. Outline, filled, or filled with the secondary colour and outlined with the primary; outline width and corner radius. Drag to draw, then move, resize (8 handles) and rotate (the dot) the shape, and change its options or colours, before placing it with Enter or by clicking elsewhere. Esc or Ctrl+Z drops it. Shift keeps it square, snaps lines to 45° and rotation to 15°. Outlines sit inside the shape's edge, so a 64×64 box stays 64×64. |
| Moving and resizing pixels (M) | Works on what you just pasted, on the selected pixels, or on the whole layer if nothing is selected. Drag to move, use the 8 handles to resize and the dot to rotate, or type a width or height. Corners keep the proportions (a checkbox, and Shift turns it around for one drag); drag a handle past the other side to mirror. Shift rotates in steps of 15°. Smooth or nearest-pixel sampling. The Centre button puts it in the middle of the image. Until you change those pixels or the selection some other way, each resize starts from the original pixels, so shrinking a logo and growing it back loses nothing. A pasted image that is larger than the texture can be shrunk to fit. |
| Text (T) | Click the image and type, in any font on your computer (the font list has a filter and a sample of each). Size in pixels, bold, italic, underline, strikeout, left/center/right, antialiasing on or off. While typing you can move the text (four-arrow handle or the frame), turn it (the dot, Shift snaps to 15°), resize it (corners), and change its font, style or colour. Esc, or clicking elsewhere, turns it into pixels. Works on a single channel too, e.g. text into alpha. |
| Copy and paste | Copied pixels can be pasted into other programs, and images copied there (a browser, a screenshot tool) into Malen.org, as a new layer or a new image. Colour under transparent pixels is kept, if the other program keeps it. |
| Layers | Add, delete, duplicate, merge down, reorder, centre on the image (by what can be seen on the layer), hide/show, opacity, 10 blend modes, rename, import a file as a layer. |
| History | Unlimited undo. Click any step in the History panel to jump back to it. |
| Adjustments | Hue/saturation, brightness/contrast, levels (with live preview), invert, black and white. |
| Alpha and channels | Press **A** to see alpha as greyscale, and paint it directly with the normal tools. View R, G, B, A or colour-without-alpha from the status bar. In a single-channel view, painting, filling, gradients, invert, levels and brightness/contrast change only that channel. Copy, swap, invert or fill channels, put greyscale into a channel, and label channels per texture (e.g. "A = gloss"). Colour hidden under fully transparent pixels is kept, never thrown away. |
| Canvas | New image, resize and canvas size all offer power-of-two presets (256 to 8192). The status bar warns when a size isn't a power of two. Crop to selection, flip, rotate, flatten. |
| Comfort | Paint.NET-style single-letter tool keys, recent files, last folder remembered, tabs with thumbnails, pixel grid at high zoom, crash logs. |

Help > Keyboard Shortcuts lists every shortcut.

![The Text tool](docs/screenshots/text-tool.png)

## Mods list

The **Mods** list on the left (toolbar **Mods**, View > Mods List, Ctrl+Shift+M)
lists every mod Modular Creation Engine (MCE) knows about, grouped the same way as the
editor's Mods list: Staging area, Mods folders, Mod Hub, Game & DLC. Click a
mod to list its textures underneath (grouped by folder, with a filter), and
click a texture to open it in a tab, or switch to its tab if it's already
open. Switching tabs moves the list to that texture's mod.

The folders come from MCE's Settings, so both apps list the same
mods; Refresh reads them again. Textures in the game or Mod Hub folders are
read only: Save asks where to put a copy, starting in your staging area.

![The Mods list on the left](docs/screenshots/mods-list.png)

## Wrapped View

Click **Wrapped View** in the toolbar (or View > Wrapped View, Ctrl+Shift+W)
to see the open texture on its TPF3 model, beside the canvas, updated live as
you paint.

- Malen finds the model itself: it looks through the texture's mod for the
  `.mtl` files that name the texture and the `.mdl` files that use them. If
  several models use it, pick one from the list; **Browse…** opens any `.mdl`.
  Your choice is remembered per texture.
- Parts that use the texture show your canvas; the rest of the model keeps its
  own textures (tick **Fade other parts** to grey them out). The materials
  list lets you show the image on other parts too, e.g. to see where a
  metal/gloss/AO map lands.
- **Hover the model** and a crosshair shows that spot on the canvas. **Hover
  the canvas** and dots show where that pixel ends up on the model (hollow
  dots are on the far side).
- Each material in the list has two boxes: the left one shows or hides its
  parts, the right one puts the open image on them. **Only this image** hides
  everything that doesn't show the open image; **Show all** brings it back.
- Drag to turn, right-drag to move, scroll to zoom, double-click to frame.
- **Flip V** reads the open image upside down (the model's other textures are never flipped), in case the image is flipped
  compared with the game.
- Models are read with MCE's own code, and MCE's folder
  settings (game install, mods folders, Mod Hub) are used to find textures
  the model borrows from the base game or other mods.

### Shrink UVs

A model spliced together in MCE keeps the textures of every model its pieces came from,
and uses only a part of each. **Shrink UVs…** in the Wrapped View puts the parts it uses on
one smaller sheet, with its normal, metal/gloss/AO and recolour maps, and moves the UVs to
match. The model looks the same afterwards.

- The size it offers first keeps every pixel. Smaller ones cost detail, and say how much.
- It makes new textures, materials and meshes and changes only this `.mdl`, so other models
  that share the old textures stay as they are. A backup of the `.mdl` goes to
  `~/.local/state/malen/backups`, and **Undo** takes it all back.
- Left as they are: lamps and lit windows, overlays, moving textures, textures that repeat
  across a part, and materials still written the TPF2 way. Decals are left out until ticked.

## Testing DDS in game

Nobody has documented which DDS types TPF3 accepts, so the plan is to test:
save the same texture once as **BC1**, **BC3**, **BC7** and **uncompressed**
(Save As, then pick the compression), and check which load and look right in
game. Try BC3 with the old-style header first; that is what older engines
usually expect.

## If it crashes

A detailed log (with a full backtrace) is written to
`~/.var/app/io.github.thequartzite.Malen/.local/state/malen/crash-<time>.log`
(or `~/.local/state/malen/` when run outside the Flatpak). Help > About shows
the exact folder. The next start offers to report it.

## What changed

Help → Changes by Tool lists the changes made to each tool, by version, and searches them.
Pick a tool to see only its changes; **Show it** picks or opens the tool.

A tool that is new or has changed since the version you had carries a mark until you use
it; point at it to see what changed. **Clear the marks** in the window takes them
all off. Fixes don't mark a tool, and nothing is marked after a first install. The marks are
kept in `~/.config/model-editor-goty/malen.changes.json`.

When an update is out, **What's new** in the update bar rolls down the notes of every
version between yours and the new one, before you install it.

All of this comes from [CHANGELOG.md](CHANGELOG.md), which also fills in the release's page
on GitHub. A new version needs its notes at the top of that file; a test fails without them.
Malen and MCE share one version number, so a new version is always made of both.

## Reporting a bug

Help > Report a Bug fills in an issue on this project's GitHub page, for you to look
over and post there. It is the same window as MCE's; its README
[says what goes in a report](../model-editor/README.md#reporting-a-bug).

## Not yet

Clone stamp, recolour tool, curves, effects (blur, sharpen,
noise...), tiling preview, UV wireframe overlay, painting directly on the 3D model, normal
map helpers, livery palettes, batch export. Panels are fixed for now; tearing
them off into floating windows comes later.

## Developing

```sh
cd malen
cargo run            # debug build (still optimised enough to paint smoothly)
cargo test
```

Rust 1.95 or newer. Code layout:

- `document.rs` layers, blend modes and compositing
- `selection.rs`, `paint.rs`, `adjust.rs` the pixel operations
- `lift.rs` moving, resizing and rotating pixels
- `shapes.rs` shapes and the polygon rasteriser; `text.rs` fonts, text layout and editing;
  `text_tool.rs` the text tool on the canvas
- `history.rs` undo (snapshots that share unchanged layers)
- `io/` file formats (`dds.rs`, `ora.rs`, the rest in `mod.rs`)
- `app.rs`, `panels.rs`, `canvas.rs`, `dialogs.rs` the window
