# Modular Creation Engine and Malen.org

Two apps for making Transport Fever 3 (TPF3) mods, above all repaints of vehicles, on
Linux (built and used on Bazzite, Wayland) and Windows:

- **[Modular Creation Engine](#modular-creation-engine)**, or MCE for short, opens,
  previews, changes and checks vehicle mods.
- **[Malen.org](#malenorg)** is an image editor for their textures, laid out like
  Paint.NET.

![Modular Creation Engine with a repainted locomotive open](model-editor/docs/screenshots/3d-preview.png)

## Download

| | Linux | Windows 10 and 11 |
|---|---|---|
| **[Modular Creation Engine](https://github.com/TheQuartzite/Model-Editor-GOTY-Edition/releases?q=model-editor&expanded=true)** | `.AppImage` | `.exe` |
| **[Malen.org](https://github.com/TheQuartzite/Model-Editor-GOTY-Edition/releases?q=malen&expanded=true)** | `.AppImage` | `.exe` |

Take the newest version at the top of the list. After that, both apps update themselves.

- **Linux:** make the `.AppImage` executable (`chmod +x`), or open it with Gear Lever.
- **Windows:** there's nothing to install. Keep the `.exe` in a folder of your own,
  such as `Documents\TPF3 tools` (not Program Files, or it can't update itself). The
  first time, Windows may say it "protected your PC" because the file isn't signed:
  choose **More info**, then **Run anyway**.

TPF3's official Model Editor is a different program, and is still needed alongside them.
MCE was called TPF3 Model Editor up to 7.0.4. Copies from then update themselves to it
and keep their settings.

## Modular Creation Engine

| Tool | What it does |
|---|---|
| Livery Wizard | Makes a repaint of a vehicle from the game, your mods or the Mod Hub: you tick what to repaint, and it copies those textures into your mod to paint over and writes the model, materials and `mod.json`. |
| 3D preview | Shows the whole model with its textures, reflections, lights, labels and animations, and updates when a texture is saved. |
| Decals | Puts a picture, or a part of a decal sheet, on the model, cut to the shape of the surface under it, or makes a nameplate, plaque or badge with depth. |
| Add or remove parts | Takes parts off a model, or adds parts and pantographs from other models. |
| Materials | Changes a material's type, textures and settings, such as its albedo scale, and shows them on the model before you save. |
| Import FBX | Turns an `.fbx` exported by Blender into a new model, or into parts of the open one: meshes, LODs, materials, textures, animations and lights. |
| Port a mod | Turns the trains, trams, buses, trucks, planes and ships of a TPF1 or TPF2 mod into a new TPF3 mod, and leaves out the files it doesn't need. |
| Model Splicer | Cuts or copies a piece of a model, such as a cab, and pastes it elsewhere on that model or onto another, moved, turned or scaled. Also deletes pieces, and shortens a vehicle by taking a section out. |
| Recess Cutter | Cuts a recess into a roof, for a pantograph to stand in. |
| Tilt | Makes a train's body lean into curves. |
| Pantographs | Makes a pantograph rise to the overhead wire and fold away without one. |
| Labels and seats | Places labels, passenger and driver seats, and the entry points at the doors, by clicking and dragging in the 3D view. |
| Lights | Adds headlights, marker lights and taillights with a halogen or LED matrix lamp, changes the ones a model has, and lights its inside. |
| Model details | Edits the values in the `.mdl` file: name, years, price, speed, weight, engines, particle emitters and the rest. |
| Multiple units | Shows a fixed train set as a whole, and changes its cars and their order. |
| Asset menus | Puts vehicles and other models in the game's asset menus, to be placed by hand, with liveries and light variants to pick from. |
| Icon Maker | Renders the vehicle's in-game icons from the 3D preview. |
| Validate | Lists missing files, wrong paths and broken rules of the official modding docs. |
| Staging areas | Compares the staging area you work in with the one the game reads, and copies the newer files either way. |
| Dependencies and Export | Finds the mods a mod needs, and writes a copy without the files it shares with them. |

| | |
|---|---|
| ![Livery Wizard](model-editor/docs/screenshots/livery-wizard.png) | ![Placing a decal](model-editor/docs/screenshots/decals.png) |
| Livery Wizard | Decals |
| ![Adding a pantograph](model-editor/docs/screenshots/pantograph.png) | ![Model details](model-editor/docs/screenshots/model-details.png) |
| A pantograph from another vehicle | Model details |

[Everything MCE does, and how to build it](model-editor/README.md)

## Malen.org

- Opens and saves DDS (BC1, BC3, BC5, BC7 or uncompressed, with mipmaps), TGA, PNG,
  JPG, BMP and layered OpenRaster files.
- Layers with blend modes, selections, shapes, text, gradients, adjustments and
  unlimited undo, with Paint.NET's single-letter tool keys.
- Shows and paints the red, green, blue and alpha channels one at a time.
- **Wrapped View** shows the open texture on its 3D model while you paint.
- **Mods** lists the textures of every mod MCE knows about.

![Malen.org with a texture and its model in the Wrapped View](malen/docs/screenshots/wrapped-view.png)

[Everything Malen.org does, and how to build it](malen/README.md)

## Reporting a bug

In either app, choose **Help → Report a bug**: it fills in the details for you. If the app
doesn't start, write an
[issue](https://github.com/TheQuartzite/Model-Editor-GOTY-Edition/issues/new) yourself.

## About

Both apps are written in Rust. They are personal tools, shared as they are.
Transport Fever 3 is a game by Urban Games. This project is not affiliated with or
endorsed by them. The locomotives in the pictures were made for this page.

## Licence

[MIT](LICENSE). The bundled fonts (Lato, IBM Plex) are under the SIL Open Font
Licence; see the `OFL.txt` files next to them.
