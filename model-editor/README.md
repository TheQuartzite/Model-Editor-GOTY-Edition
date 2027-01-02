# Modular Creation Engine

Modular Creation Engine (MCE) is a model editor for Transport Fever 3 reskins, for Linux
(Bazzite, Wayland) and Windows.
It repaints vehicles, previews them in 3D, edits the values and parts of their models,
and checks mods for problems. TPF3's official Model Editor stays installed alongside;
nothing here replaces or touches it.

![Main window](docs/screenshots/main-window.png)

## Install (AppImage)

Download the `.AppImage` from the
[Releases page](https://github.com/TheQuartzite/Model-Editor-GOTY-Edition/releases?q=model-editor&expanded=true).
Make it executable (`chmod +x`) and run it. The first time, a banner
offers **Add to app menu**: that writes
`~/.local/share/applications/io.github.thequartzite.TF3ModelEditor.desktop` and the
icon under `~/.local/share/icons/hicolor/`, so the editor shows in the launcher
with its own icon, and the taskbar shows that icon too (the entry's
`StartupWMClass` matches the window's Wayland app id). Each start re-points the
entry at the AppImage you ran, so an update that renames the file keeps working.
**Help › Remove from app menu** takes it out again. If Gear Lever (or
AppImageLauncher) already added the AppImage, the editor sees that and leaves it
alone.

### Earlier names

MCE was called TF3 Model Editor up to 0.5.36 and TPF3 Model Editor up to 7.0.4. The name
you see has changed; what other things depend on has not:

- Settings, crash logs, backups, the Model Splicer's clipboard and the cache stay in the
  folders named `tpf3-model-editor`. (0.5.37 and later rename them from
  `tf3-model-editor` the first time they start.)
- The program is still `tpf3-model-editor`, and the command line tool `tpf3me`.
- The app id is still `io.github.thequartzite.TF3ModelEditor`: menu entries, pinned
  icons and Flatpak installs are tied to it.
- Release tags still start with `model-editor-v`, and each release also has its files
  under both old names, because older copies look for those when they update
  (`packaging/old-names.sh`).
- An update replaces the file you have and keeps its name, so a copy named
  `TPF3-Model-Editor…` stays named that. You can rename it yourself.

The icon is `flatpak/io.github.thequartzite.TF3ModelEditor.svg`. After changing it,
re-render the PNG sizes with
`node packaging/icons/render-icons.js model-editor/flatpak/io.github.thequartzite.TF3ModelEditor.svg model-editor/crates/editor/assets/icon`
from the repo root.

## Install (Flatpak, Bazzite)

```sh
cd model-editor
./flatpak/build.sh
flatpak run io.github.thequartzite.TF3ModelEditor
```

The build uses the Freedesktop 25.08 runtime and its Rust extension, and downloads
crates while building. On Bazzite, if `flatpak-builder` isn't installed, the script
uses the `org.flatpak.Builder` Flatpak instead (`flatpak install flathub org.flatpak.Builder`).
The app can read and write anywhere in your home folder, which covers mods, the
Steam library and your art files. It never writes inside the game folder.

To run without Flatpak: `cargo run --release -p tpf3-model-editor`.

## Windows

Download `Modular-Creation-Engine.exe` from the Releases page and run it; see the
[main README](../README.md#download) for the first start. Differences from Linux:

- Settings are in `%APPDATA%\tpf3-model-editor`; crash logs, backups and
  unpacked game archives in `%LOCALAPPDATA%\tpf3-model-editor`.
- The game is found in every Steam library, and where GOG and Epic install by default.
- For **Art app command** in Settings, **Browse…** picks the program, e.g. `Malen.org.exe`.
- An update can't overwrite the running program, so the old one waits as
  `Modular-Creation-Engine.exe.old` until the next start.
- The `tpf3me` command line tool isn't in the download; build it with
  `cargo build --release -p tpf3me`.

To build the `.exe` yourself: `packaging/windows/build-exe.sh model-editor` in Git Bash.

## Staging areas

Tools → Staging areas, or Ctrl+Shift+G (`tpf3-model-editor --staging` opens it directly).
For when you work in a staging area of your own (such as `~/Documents/tpf3/staging_area`)
and the game reads another: `<steam>/userdata/<account>/3493540/local/staging_area`. The
game's is found by itself, in Flatpak Steam too; **Change…** or Settings sets it by hand.

![The Staging areas window](docs/screenshots/staging-areas.png)

- The list shows every mod in either folder, and which copy is newer.
- **Newest of each file** copies each file from where it was saved last to the other
  folder. **Yours to the game's** and **The game's to yours** go one way, and can remove
  files the other copy doesn't have. The list beside each file changes what happens to it.
- A file that's only in the game's copy stays there unless you say otherwise, since you
  may have renamed or deleted yours. Files in `_metadata/` are copied to yours.
- `_metadata/mod.io_fileid.txt`, which the game writes after the first upload, is never
  replaced or removed unless you pick that for the file itself. Without it, the next
  upload would make a second mod.io entry.
- **Update all** does *Newest of each file* for every mod that's in both.
- Replaced and removed files are kept in `~/.local/state/tpf3-model-editor/backups/`.
  Files and folders whose name starts with a dot are left out.

The Mods panel lists the game's staging area as its own group. Right-click a mod in either
staging area to compare it with the other.

## First start

The first start after installing plays a short animation (any key or click skips it),
then shows three pages:

- **Folders:** searches for the staging area, the mod.io mod install folder and the
  game. The switch *I know what I'm doing* lets you select each folder yourself.
- **Art app:** links Malen.org if it is on the computer, or another art app.
- **Tour:** points at each part of the window and says what it does.

Updates don't show it: it only appears when there are no saved settings. *Help ›
First-start setup…* and *Help › Tour of the window* show it again.

## Packed game files

The game ships the base game, the DLCs and mods it has cooked with `content/` packed
into `.zip` archives. The editor reads inside them: packed vehicles show up in the
Livery Wizard, and the 3D preview finds packed meshes, materials and textures. The
first time a packed file is needed, its whole archive is unpacked once into
`~/.cache/tpf3-model-editor/unpacked/` (unpacked again if the game updates it). That
folder is only a cache and can be deleted at any time. The game folder is never
written to.

Validate only calls a base-game file missing when it's sure. If an archive can't be
read or unpacked, if the game folder looks incomplete, or if the game's default dirt
and rust textures (`::/vehicle/shared/mat/tex/`) don't turn up, it adds one note that
says why instead of an error for every material. A wrong base-game path is still an
error.

## Starting a mod

File → New mod, **New mod…** above the Mods list, or Ctrl+N (`tpf3-model-editor --new-mod`).

![The New mod window](docs/screenshots/new-mod.png)

Give it a name. The mod id is made from your name and the mod's, as the TPF3 wiki
recommends (`author_modname`), and names the mod's folder; you can type another. It goes in
your staging area unless you choose another folder. An id that another of your mods has, or
a folder that is there already, is refused.

It writes `mod.json`, `_metadata/modinfo.json` and an empty `content/`, and opens the mod.
From there **Import FBX…** makes a model in it, and the **Livery Wizard…** copies a vehicle
into it. **Mod details…** edits its description, creators and tags.

## The Livery Wizard

Tools → Livery Wizard, the **LIVERY WIZARD** button, or Ctrl+L.

A panel beside the 3D view makes a new livery of the open vehicle. It's also the way to
get a vehicle from the base game into a mod of your own, for decals or new parts.

1. **Vehicle.** The one that's open. **Change…** finds another in the base game or any
   installed mod, with search, or opens an `.mdl` file.
2. **Tick what to repaint.** A ticked material gets a copy of its base colour in your mod,
   ready to paint over. If you have a painted `.dds` or `.tga` already, choose **Use a
   file…** instead. *Other textures* has the rest, such as the normal map. Everything
   else keeps using the original. With nothing ticked, only the model is copied.
3. **Name it.** Type the livery's name. The mod's name, its id and the file names follow
   from it until you change them (*More* has those and the years). It goes in a new mod in
   your staging area, or in a mod you choose at **Add to**.

**Create livery** writes the files, opens the new model, validates the mod, and opens the
copied textures in your art app if that box is ticked. A file that exists already is only
replaced once you tick it, and the old one goes to the backups folder.

It writes:

- a copy of the `.mdl`, with every mesh and material path pointed back at the
  original (`orig_mod::/vehicle/...` or `::/...`) except the repainted materials;
  the new name; and any new years;
- a copy of each repainted `.mtl`, with untouched maps pointing at the original and
  the new ones at your textures (`tex/<file>_<material>_alb.dds` and so on);
- those textures;
- `mod.json` with a dependency on the original mod (merged if the mod exists);
- `_metadata/modinfo.json` crediting you as creator and the original author as
  `BASED_ON` (only for a new mod).

Press **Screenshot** to make the vehicle's in-game icons (see
[Icon Maker](#icon-maker-in-game-icons)). `tpf3-model-editor --wizard` opens the panel
directly.

![Livery Wizard](docs/screenshots/livery-wizard.png)

## Mods from the Mod Hub (mod.io)

File → Mod Hub mods, or Ctrl+Shift+M (`tpf3-model-editor --hub` opens it directly).
Lists every mod you've subscribed to in TPF3's in-game Mod Hub, with its vehicles.

- **Open** shows a vehicle in the 3D preview and model tree, straight from the Mod Hub folder.
- **Repaint…** starts the Livery Wizard on it. The repaint depends on the Mod Hub
  mod; nothing is copied.
- In the Mods panel, Mod Hub mods are marked **Mod Hub** and listed by their name
  (from `_metadata/modinfo.json`, else their mod id) instead of the mod.io number,
  so the filter finds them by name. Open one and press **Copy to edit…** (or
  right-click it in the list) to jump straight to the copy below.
- **Copy to a folder of your choice** makes an editable copy of the whole mod.
  Press **Choose folder…** (or **Quick picks…**: your staging area,
  `…/3493540/local/staging_area`, your mods folders and the folders you used last) and
  the window shows the exact folder the copy will be, before you press **Copy**.
  Nothing is chosen for you; the folder you pick is remembered for next time and
  added to the editor's mods folders. TPF3 only loads mods from its mods folder
  (`…/Steam/userdata/<account>/3493540/local/mods`). By default the copy gets a new mod id (`<id>_local`) and every
  `<id>::` path inside it is changed to match, so it can be on in game next to
  the original. **Keep original** keeps the id instead; then turn the Mod Hub
  one off in game. The copy is made in a hidden folder and moved into place at
  the end, so a failed copy leaves nothing behind.

The Mod Hub folder is never written to: the game updates and deletes mods there.
The Livery Wizard refuses to write into it, as it does for the game folder.

The editor looks for it in these places, and uses the first that exists (or set
it in Settings):

| Setup | Folder |
|---|---|
| Native Linux (TPF3 wiki) | `~/mod.io/common/10640/mods/` |
| Older mod.io layout | `~/mod.io/10640/mods/` or `~/.local/share/mod.io/10640/mods/` |
| Flatpak Steam | the same under `~/.var/app/com.valvesoftware.Steam/` |
| Windows | `C:\Users\Public\mod.io\10640\mods\` |
| Windows build under Proton | `…/steamapps/compatdata/3493540/pfx/drive_c/users/Public/mod.io/10640/mods/` |

10640 is TPF3's id on mod.io. Each mod sits in a folder named by its mod.io id; the
editor finds `mod.json` in it or one or two folders down. Your own mods folder is
found too, when none is set: `~/.local/share/Steam/userdata/<account>/3493540/local/mods`
(on Windows, the same under the Steam folder, or `%APPDATA%\Transport Fever 3\mods` for GOG and Epic).

Mod Hub mods also appear in the Livery Wizard's vehicle list, and references into
them (`<id>::/...`) are checked by the validator. If you have an edited copy with the
same id in your own mods folder, that one is used.

From the command line:

```sh
tpf3me hub                          # list Mod Hub mods and where they are
tpf3me hub port 5123456 --to ~/my_mods   # copy one (by mod.io id or modId) into ~/my_mods
tpf3me hub port db_br218 --to ~/my_mods --id db_br218   # keep the id
```

`--mods` on `validate` and `scene` accepts the Mod Hub folder as well.

![Mod Hub mods](docs/screenshots/mod-hub.png)
![Choosing where the copy goes](docs/screenshots/copy-to-staging.png)

## Dependencies and export

Tools → **Dependencies…** (Ctrl+Shift+D) and **Export mod…** (Ctrl+Shift+E) open the
same window (`tpf3-model-editor <mod> --deps` or `--export` opens it directly).

**Dependencies.** TPF3 mods don't overlay each other: a mod uses another one's files
only through paths like `other_mod::/vehicle/x.mdl`. The editor finds every mod the
open mod needs, from three places:

- `mod.json` `dependencies` (by mod id, with the name and download link if given);
- `_metadata/modinfo.json` `dependencies` (by mod.io id, which is also the name of
  the mod's folder in the Mod Hub folder);
- the `"other_mod::..."` paths inside the mod's own files.

Each one is looked up in your mods folders, the Mod Hub folder and the game's DLCs,
and then its own dependencies are followed too (up to four levels). Found mods are
read from where they are, nothing is copied, so models that use their meshes,
materials and textures load in the preview and pass the validator. A missing one is
named in the status bar when the mod opens; **Locate…** points the editor at a mod
folder anywhere on disk (remembered in Settings, and it wins over another copy with
the same id). **Add to mod.json** declares one that files use but `mod.json` doesn't
list.

![Dependencies](docs/screenshots/dependencies.png)

**Export.** Writes a clean copy of the mod into another folder (such as your staging
area), without the files it shares with its dependencies, the mod it was copied
from (copies made with the Mod Hub window are remembered) or the base game. Your
working folder isn't changed, so you can keep every file there while you work.

- A texture, mesh, blob, material, animation or sound that is byte-for-byte the same
  as one in a ticked source is left out, and every path to it is pointed at the
  source's file (`kiel_citybus::/vehicle/bus/tex/body_nrm.dds`).
- Models (`.mdl`), scripts and anything else are always kept.
- A material or mesh is only left out when it is at the same path in the source and
  everything it points to is left out from that source too. So a material whose
  texture you repainted stays, with its other textures pointed at the original.
  Textures can match anywhere in a source.
- Files that a script (`.lua`, `.tl`) names are kept, since paths built in code
  can't be followed.
- `mod.json` gets every mod the export now needs, including mods your files already
  pointed into without declaring them; `modinfo.json` gets the mod.io ids of Mod Hub
  sources, so mod.io links the mods.
- Hidden files and backups (`*~`, `*.bak`) are skipped.

**Check files** lists what is kept, left out and rewritten before anything is
written. An existing export is only replaced when you tick **Replace**, and the old
one is moved to the editor's backups. The game and Mod Hub folders are never written to.

![Export](docs/screenshots/export.png)

## The 3D preview

Opening a model shows the whole thing in the middle of the window, put together the
way the game does it: every node of the chosen LOD moved into place by its `transf`
(and its parents'), each mesh part with its own material, and each material's base
colour texture (`.dds` or `.tga`) applied. Wheels and bogies that share one mesh show
up at each of their positions. See-through materials (`PHYS_TRANSPARENT…`) are
drawn solid where their texture is opaque and see-through only where its alpha is
low, so a body that keeps its windows in the same texture looks solid with clear
windows. If such a texture can't be loaded, the part is drawn solid blue-grey and
the problem is listed. Cut-out materials (`alpha_test.cutout`, `map_color_alpha`)
drop the pixels their alpha switches off.

![3D preview](docs/screenshots/3d-preview.png)

- **Mouse:** left-drag turns the model, **Ctrl + left-drag moves the sun**
  (sideways round the model, up and down for its height; the shadow and shading
  follow, and it's remembered), right- or middle-drag moves the model, the wheel
  zooms, double-click (or **Frame**) fits it back in view. *Options › Graphics*
  shows where the sun is and has **Reset sun**.

  ![Moving the sun](docs/screenshots/sun-drag.png)
- **Load animation:** a freshly opened model sweeps in as a wireframe, then its
  surfaces build over it (about a second). Reloads after a save don't replay it.
  Turn it off in *Options › Graphics* or *Help › Settings › Embellishments*.

  ![Load animation](docs/screenshots/load-animation.gif)
- **LOD:** pick any LOD from the list at the top.
- **Live reload:** save a texture in your art app (or edit an `.mtl`/`.mdl`) and the
  preview updates by itself within a second, keeping the camera where it was.
  **Reload** forces it.
- **Highlight:** selecting a mesh or material in the tree makes every part that
  uses it glow orange, so you can see which texture paints what.
- **Problems:** anything that can't be found or read (a missing texture, a mesh
  without its `.msh.blob`, a `transf` that's a formula) is listed over the view,
  with the exact path it looked for. The rest of the model is still shown. The
  same lines go into the crash log's action list.
- **Animation:** when the model's nodes have `animations`, pick an event (doors,
  lights, `forever`, …) from the list under the toolbar and it plays on the model,
  with pause, a time slider and loop. `KEYFRAME`, `KEYFRAME_MATRIX` and `FILE_REF`
  (`.ani` files, also from the base game's archives) all work. How the game
  combines an animation with the node's own `transf` isn't documented; the preview
  applies it on top of the node (which the base game's shared light animations
  need), and reads `rot` as degrees about X, then Y, then Z.
- **View:** buttons under the toolbar switch between **Lit** (textured and
  shaded), **Geometry** (plain grey), **Wire** (edges; not on OpenGL ES drivers),
  **Flat** (textures without shading), **Normals** (surface direction as colour)
  and the three channels of the metal/gloss/AO map (**Metal**, **Gloss**, **AO**).
  **AO** darkens by the ambient occlusion baked into each material's
  `map_metal_gloss_ao`; **Shadow** draws a ground shadow under the model.
- **Options…** opens a window like the official editor's. *Rendering*: axes,
  nodes, node names, bounding box (`boundingInfo`), extent box (the geometry),
  collider, seat, entrance, light source and particle locators, waterline and
  vertex normals. *Graphics*: ambient occlusion, ground shadow and anti-aliasing
  (2×/4×/8×, after a restart; if the driver refuses it the editor opens without).
  Also there: axle, wheel, bogie, cargo bay and cargo slot locators, tangents and
  a reference figure. All of it is saved in `~/.config/tpf3-model-editor/view.json`.
- **Lights:** light parts (materials of an `EMISSIVE` type, such as the base
  game's `vehicle/<type>/emissive/*.mtl`) glow in their colour. A Lights row has a
  switch for each kind the model has: headlights, tail lights, brake lights,
  blinkers (they blink), interior and other. **Night** darkens everything else
  so the lights stand out. Interior lighting brightens surfaces whose material
  has the interior bit (32) in `light_receiver.lightMask`. TPF3 doesn't say which
  light is which, so the preview guesses from node, mesh and material names and
  the events that switch them (`headlights`, `train_red_lights.mtl`,
  `brake_lights_on`, `back_forward_parts_on`…). `tpf3me scene` shows the guess.
- **Light projection:** the model's `lightSourceList` lights shine on the model
  and on a dark ground plane, with their colour, `strength`, reach (`radius`) and
  spot cone (`angleMin`/`angleMax`, the spot pointing along the light's own X
  axis), so you can see how strong headlights and tail lights are; turn **Night**
  on to judge them as in game. Each light follows its `meshId` node through
  animations, and lights go out with the Lights switches (headlights,
  tail lights… guessed from `lightId`/`meshId`, a red colour, or a forward spot).
  Interior lights (`mask = 32`) only light interior materials. Up to 16 lights at
  once, brightest first. The cone axis and degree units come from shipped files,
  not from documentation.

  ![Light projection at night](docs/screenshots/light-projection.png)
- **Labels:** `labelList` labels (destination boards, line numbers) are drawn
  on their boards with sample text: a Labels row lets you type the line and
  destination (and name), so you can check how they fit. `alignment`,
  `verticalAlignment`, `fitting` (`SCALE`/`CUT`), `nLines`, `color`, `alpha` and
  `EMISSIVE` (stays bright at night) are followed; a faint outline shows each
  board's area. Labels are drawn over the picture, so a board facing away is hidden,
  but one behind another part (from an odd angle) can still show through.
- **Label numbers:** tick **Numbers** in the Labels row to highlight every label and
  show its number, so you can tell which entry is in the wrong place. The number is
  the label's place in the `.mdl`'s `labelList.labels`, counted from 1, the same as
  in Validate's messages and on the All values tab. Entries of type `NONE` count
  too, though they aren't drawn. Labels behind or inside the body show through it,
  and ones whose text faces away from you are faint. Point at a number for the
  label's type and size, or click it to change it in Labels and seats. In a
  multiple unit, each car's labels are counted in that car's own model.

  ![Every label highlighted, with its number](docs/screenshots/label-numbers.png)
- **Base colour:** the preview uses `map_albedo_opacity`, `map_albedo`,
  `map_albedo_gloss`, `map_color_alpha` or `map_color`, or failing those any
  `map_albedo…`/`map_color…` slot. A material without one is listed as a problem
  with the slots it does have.
- **Flip textures:** turns every texture upside down. TPF3's texture orientation
  isn't documented and the preview hasn't been checked against real game files
  yet; if a livery appears mirrored top to bottom, tick this and report it so the
  default can be fixed.

#### Reflections and roughness

With **Reflections** ticked (it is from the start), the Lit view shows how shiny, rough or
metallic each surface is:

- **Metal, gloss and AO** come from `map_metal_gloss_ao`. The glossier a surface, the
  sharper it reflects. A material with `map_albedo_gloss` instead takes its gloss from
  there, and one with neither counts as half-shiny paint.
- **Bumps** come from `map_normal`, as strong as `normal_scale` says.
- **`albedo_scale`** and **`alpha_scale`** change the colour and how see-through a material
  is, also with Reflections off.
- **The surroundings** are a made-up landscape: sky with clouds, trees and hills on the
  horizon, grass and ballast. A model doesn't reflect itself or the vehicles near it. The
  sun's highlight follows the sun when you move it (Ctrl + left-drag).

![Reflections on paint, metal and glass](docs/screenshots/reflections.png)

The game's own light, sky and exposure aren't documented, so compare finishes with each
other here and check the final one in the game. A material with `isLegacyMaterial = true` is
drawn like any other, because how the game converts it isn't documented either. The Icon
Maker's pictures keep the plain light, which is matched to the official editor's.

With Reflections off, lighting is a plain sun-and-sky shade plus the model's light sources. Company colour, dirt and rust show when they are turned on in
*Options › Config*; otherwise the preview shows the base colour as painted.

`tpf3me scene path/to/model.mdl [--lod N]` prints the same assembly as text (parts,
materials, textures and problems), which helps when a model looks wrong.

### Speed

Loading runs off the main window, so menus keep working while a model comes in.
Textures are read on every CPU core at once, and each file only once however many
materials use it. `.dds` textures in BC1, BC2, BC3 or BC7 with their mip levels (as
the game's are) go to the graphics card as they are, without decoding: that's what
the game does too, and it uses a quarter of the video memory. Anything else (TGA,
BC4/BC5, plain DDS, or a DDS without mip levels) is decoded as before. To compare
with the decoded look, start the editor with `TPF3ME_DECODE_TEXTURES=1`.

Validating a mod also runs in the background (a spinner shows beside **Problems**),
and long lists (mods, models, a model's meshes, the Mod Hub window) only draw the
rows you can see. `cargo run --release -p tpf3-formats --example bench_load` times
loading on a made-up heavy model.

## Importing FBX models

**File › Import FBX…** (Ctrl+Shift+F, or `--import-fbx=loco.fbx`) turns an `.fbx` from
Blender or another 3D program into a new model, or into parts of the open one. The 3D view
shows the result before anything is written, and Undo in the status bar takes it back.

![The Import FBX panel](docs/screenshots/import-fbx.png)

- **What comes along:** parts and how they are attached, one or two UV maps, normals,
  materials with their pictures, animations, lights, and the specially named objects of the
  official editor: `|seat_…`, `|label`, `|bounding_box`, `|extent`, `|collider_list`, and
  empties with `emitter` in their name.
- **Names** follow the official editor's rules. The object's name is the part's name,
  anything after `#` is ignored, and `paint|PHYSICAL_NRML_MAP` gives a material its type.
  A name with a `/` in it is a path to a mesh or material that is there already.
- **LODs:** `loco_lod0.fbx`, `loco_lod1.fbx` and so on in one folder are read together.
  Objects named `body_lod0`, `body_lod1` in a single file work too.
- **Textures** are found through the file, or beside it by their endings (`_alb`, `_nrm`,
  `_mga` and the rest). PNG and JPG pictures become `.dds` (normal maps `.tga`); `.dds` and `.tga` are copied as
  they are. Separate metal and roughness pictures are joined into one.
- **Direction:** vehicles point along X. If the model is longer sideways, the panel offers
  a quarter turn. 1 unit in Blender is 1 m.
- **Animations** are named after the event that plays them. In Blender, put each in an NLA
  strip of that name.
- **Importing again** over a model gives it the new shape, and keeps its details and
  materials. *Overwrite materials that are there already* writes those anew.

Not covered: bones and skinned meshes, shape keys, and draft animals.

## Porting TPF1 and TPF2 mods

**File › Port a mod…** (Ctrl+Shift+Y, or `--port=old_mod.zip`) turns the trains,
trams, buses, trucks, planes and ships of a mod for TPF1 or TPF2 into a new TPF3 mod in your
staging area. It reads the mod's folder or a ZIP of it, and never changes the old mod.

![The Port a mod window](docs/screenshots/port-a-mod.png)

- **What comes along:** models in both of the old layouts, their meshes, materials,
  textures, animations, seats, cameras, labels, smoke, visible loads, sound sets, names in
  every language, and the menu groups. Head and tail lights that switch with the direction,
  brake lights and indicators use TPF3's own animations for it. Propellers, paddles,
  rudders, ailerons, elevators, flaps and landing, beacon and strobe lights get animations
  that do what the old settings said.
- **What changes:** every file gets a plain lower-case name in one folder. TGA textures,
  and DDS textures in a format TPF3 doesn't take, become DDS. Speeds, weights and ages are
  worked out in TPF3's units, and cargo types become TPF3's.
- **Clean up:** files that no ticked vehicle needs are left out. Identical files are kept
  once, and copies of the game's dirt and rust textures are replaced by the game's own.
  Both can be switched off.
- **Sounds:** a mod's own sound set is converted. For one that can't be, or that isn't in
  the mod, choose one of the game's. Set the game folder in Settings to choose from all of
  them: without it only the sets known by name are offered, and none for planes and ships.
- **Afterwards** the first vehicle opens in the 3D preview, and a list says what still
  needs a hand, with a button for the tool that does it.

![A ported locomotive and the list of what is left to do](docs/screenshots/port-report.png)

Not covered: private cars, constructions, assets and scripts. Flags on ships don't wave.
Which way rudders, ailerons, elevators and flaps turn, and which side a tram's indicators
are on, isn't certain, so look at them in the game. Parts that a
mod borrowed from the old game or from another mod are left out and listed. The menu
pictures have to be made anew with the Icon Maker.

The creators of the old mod are credited in the new one. Ask them before you share a port.

What differs between the games was worked out from TPF3's wiki and two MIT-licensed
projects: [tpf2-to-tpf3-agent-kit](https://github.com/3rdJCG/tpf2-to-tpf3-agent-kit) and
[TpF2-TpF3-Vehicle-Converter](https://github.com/kozutti/TpF2-TpF3-Vehicle-Converter).

## Icon Maker (in-game icons)

**Screenshot** (top right, Ctrl+Shift+I, or Tools › Icon Maker) opens a
window that renders the open vehicle's icons from the 3D preview and saves them in
`icons/` beside the `.mdl`, named as the base game names them (eCitaro:
`icons/ecitaro_store@2x.tga` and so on). The game finds them there without any
change to the model.

| File | Where the game shows it | Drawn as |
|---|---|---|
| `<name>_store@2x.tga` | Vehicle Store details | three-quarter view, front on the right, from low and close, filling the picture; 512 × 288 (an existing file keeps its size) |
| `<name>_icon_small@2x.tga` | Vehicle Store compact list | side view of the same side as the official editor's (front on the right), 16 px per metre, 112 px high (trams 96); trains and trams stand on a strip of track |
| `<name>_icon_small_cblend@2x.tga` | colours the small icon in the company colour | the same view, grey where `map_cblend_dirt_rust` allows recolouring |
| `<name>_icon20@2x.tga`, `..._icon20_cblend@2x.tga` | line and vehicle windows, other lists | the side view at 40 px high |

Lighting is brighter than the preview's, to match the official editor's pictures.
Every picture has a see-through background, the model at rest with its lights
off, and no grid, shadow or labels. Meshes hidden in the model tree are left out.
If the model's `description` points `icon3d`, `iconSmall` or `icon20` at other
files (a copied model often points at the original's icons), the window says so,
since the game would keep showing those. Game and Mod Hub files are never
written: copy the model to your staging area first.

Where the sizes come from: the base game's small icons are 112 px high for rail
vehicles and 96 for trams, with the width growing by about 16 px a metre (never
past 1024). The angles, brightness and track strip were matched by eye to the
official editor's output for the same vehicle in game. The store picture's size
isn't documented, so it's a guess, and buses and trucks get no road under them.

![The Icon Maker](docs/screenshots/icons.png)

## Model Splicer

**Tools › Model Splicer** (Ctrl+Shift+X, or `--splice` on the command line) cuts or
copies a piece of the open model and pastes it elsewhere on it, or onto another model.
It also deletes pieces, moves single doors, windows and bogies, and makes a vehicle
shorter.
A model that can't be edited where it is can still be copied from.

![A cab from another locomotive being placed](docs/screenshots/model-splicer.png)

**Cut**

- **Put the box round the piece.** Drag its square handles, click a part to put it round
  that part, or type the numbers. *Front*, *Middle*, *Back* and *Everything* are starting
  points. What the box takes is lit up.
- **Tick the parts to take.** Parts that reach out of the box are cut through at it, and
  are open there. Parts wholly inside come along as they are, with their animations and
  lights. They are in groups, such as Doors, Interior or Bogies and wheels, with one tick
  for each group. Open a group for its parts, and those for the names in the files. The
  groups go by the words in the names, so an oddly named part is under *Everything else*.
  *Only the one I clicked* leaves out what is around a coupler or a gangway.
- **Copy** or **Cut** puts the piece in the clipboard, with every LOD. Pieces stay there
  after the app is closed (`~/.local/state/tpf3-model-editor/clipboard/`).
- **Delete** takes the piece out of the model and leaves the clipboard as it is.

**Move**

Takes hold of one door, window, bogie or other part, and puts it, or a copy of it, elsewhere
on the vehicle, in every LOD that has it (`--splice-move`).

![A window on its way to another place in the bodyside](docs/screenshots/model-splicer-move.png)

- **Click what to move.** Hold Shift to add another, such as the second half of a double
  door. A part of its own keeps its name, animations, lights and wheels. A separate piece
  of a larger mesh, such as one pane, is lifted out of it. Where a window is of one piece
  with the body, the box round it is moved with all that is in it. The editor finds the
  window's edges from the frame inside it, if there is one. If not, set the box by number.
- **Place it** by dragging the arrows or typing. *Other side* takes it straight across,
  facing outwards, and doors then open with that side's. *Other end* takes it as far from
  the middle at the other end.
- **Swap the bodyside** takes the bodyside round it along, with its opening, and fills the
  old place with what was in the new one, so no hole is left. Its paint comes with it, so
  stripes and lettering may not line up. *Round it* says how much goes along. For a copy,
  the bodyside there makes room for the one round the copy.
- **What is in the way there**, such as another door that the box only partly reaches, stays
  whole and is named in the panel.
- **What goes along:** light sources and labels in the box, the path passengers take to a
  door, and the bogie points of parts that a bogie carries. A copied bogie's axles are added
  to the vehicle's, so that they turn.

**Shorten**

Takes a section out along the vehicle and draws its two ends together until they meet, in
every LOD (`--splice-shorten`). Both ends move by half of it, so the middle stays put.

![A section of a locomotive about to be taken out](docs/screenshots/model-splicer-shorten.png)

- **Choose the section** with its two handles, with a click on the body, or by number. The
  panel says how long the vehicle is now and will be. Ends of the same shape join best,
  such as from one window to the next. A section with a bogie or wheel in it is refused.
- **Show it closed up** shows the vehicle at its new length before anything is written.
- **Tick the parts to cut through.** The others stay whole and go with the end they are
  nearest to.
- **What moves along:** bogies, wheels, doors and other parts, light sources, labels, seats,
  smoke, cameras, cargo, entrances, the collider and the bounding box. Light sources,
  labels and seats in the section are taken out. Smoke, cameras and cargo slots in it go to
  the join, and a note says so.
- **What doesn't change:** weight, capacity, power and price, which are in Model details; and
  the textures, so stripes and lettering that ran across the section may not line up. Cargo
  lanes, and colliders that aren't a box or points, are left as they are, with a note.

**Paste**

- **Place it** by dragging the arrows, clicking a surface or typing. *Size* scales it,
  as a whole or in length, width and height. *Other end* moves it to the other end of
  the vehicle, facing the other way; lights that follow the driving direction are
  switched to match. An open end snaps to the end of the model when it is within 6 cm.
- **Cut out what is in its place** takes away what the piece replaces, and the 3D view
  shows the hole while you place it. Untick a part to keep it whole. *Clearance* takes a
  little more away at the piece's own ends.
- **Keep this model's bogies and wheels** leaves the piece's out, because the game turns
  only the wheels that the vehicle's details name. A bogie that was cut out of the same
  model goes back under its own name. Without the tick, the piece's wheels are added to
  those the vehicle lists, so that they turn; front wheels that go to the other end no
  longer steer.
- **Attach to** is the part the piece moves with. It starts at the body there: the
  game sets the body on the track by its bogies, and a piece attached to the vehicle
  itself stays behind on slopes and in curves. On a tilting train it is the leaning
  body.
- A piece pasted before that isn't attached to the body gets a warning above the
  buttons, with **Attach to the body**. It stays where it is.

**Wall**

A cab that was cut off its vehicle has no back wall, unless the box took that too, so
the saloon shows through the windscreen. The panel turns to this tab after such a piece
is pasted. It also works on models spliced earlier, and on any other (`--splice-wall`).

![A wall at the join behind a pasted cab](docs/screenshots/model-splicer-wall.png)

- **Place it.** It starts just inside the pasted piece. Drag its arrow, click the body or
  type the place; *At the join* brings it back.
- **Its shape** is that of the body where it stands, going straight across windows and
  leaving out rails and other narrow bumps. *Gap* is how far inside the body's outside it
  ends. The ticked parts give it its shape.
- **Its look** is one colour, on both sides. It has its own texture
  (`mat/tex/<model>_w1_alb.dds`), to paint a door on in Malen. The material is a copy of
  the body's where that can be used.
- It is a part called `wall`, attached where the body is, so *Add or remove parts* takes
  it off again. Not yet tried in the game.

The cut meshes are new files (`msh/<model>_c1_0.msh` for what is left of the model,
`msh/<model>_p1_0.msh` for the piece), so the originals stay as they are, and **Undo** in
the status bar takes it all back.
Their names are lowercase and start with at most 16 letters of the model's name, as the
game's mod upload tool objects to capitals and long names. Materials are pointed at, not
copied: with a piece from another mod, yours needs that mod.
Not moved with a piece: labels, seats, particles and the axles in the vehicle's details.
Skinned meshes can't be cut.

## Recess Cutter (pan wells)

**Tools › Recess Cutter** (Ctrl+Shift+W, or `--pan-well` on the
command line) cuts a box-shaped recess into the open vehicle's roof. The model has
to be in a mod you can edit; copy it there first if it isn't.

![Recess Cutter panel](docs/screenshots/pan-well.png)

- **Place it in the 3D view.** It starts round the pantograph if a part is named
  so. Click the roof to move it, drag the outline, or drag its square handles to
  resize it. Length, width, depth and position can also be typed. The view shows
  the cut as it will be saved.
- **Parts to cut.** Roof and ceiling are ticked, and so are small parts lying on
  them such as grilles. Pantographs, insulators, horns and small things standing
  more than 12 cm above the roof are not, and stay whole.
  Parts are kept or cut by ticking them.
- **Walls and floor.** *Own texture* makes a new material and texture in the colour
  you pick, to paint over in Malen (`mat/tex/<model>_panwell_alb.dds`). The
  material is a copy of the roof's, so it has the shape the game accepts for that
  vehicle. *Same as the roof* uses the roof's own materials and adds no textures.
- **Choose a pantograph for it next** opens the Pantograph tab (below) once the recess
  is cut, and stands whichever you choose on its floor.
- **Cut every LOD** cuts the simpler models for further away too, to the same floor.

The cut meshes are new files (`msh/<model>_panwell_0.msh` and so on, in lowercase, with at
most 16 letters of the model's name) and the `.mdl`
is pointed at them. The original meshes aren't changed, so liveries that share them
keep their roof. **Undo** in the status bar takes it all back. A pantograph the
vehicle already has isn't moved down into the recess by itself: use **Edit… › Nodes** for
that.

With its own texture the floor is two triangles and each wall one flat piece, and the
roof is cut straight across at the recess's ends and along its sides.

![A pantograph from another model in the recess](docs/screenshots/pan-well-pantograph.png)

TPF3 loads the cut body (seen in game on a converted Class 37, 2026-12-23). Wells cut
before 0.5.29 on a roof whose material couldn't be copied show a checker pattern in
game: open the tool on that model and press **Repair its texture**.

## Tilting trains

**Tools › Tilt** (Ctrl+Shift+K, or `--tilt` on the command line) makes a train's body
lean into curves. The model has to be in a mod you can edit. Each vehicle of a train
needs its own tilt.

![Tilt panel](docs/screenshots/tilt.png)

- **Set the lean.** How far it leans at most, and the height of the line it turns about.
  The angle starts at that of the game's own tilting trains. For another one, a copy of
  the game's `tilt.ani` with its angle scaled is saved beside the model
  (`ani/tilt_6.ani`), so that needs the game folder in Settings.
- **Faster through curves** sets `curveSpeedScale` to 1.25, as two of the game's tilting
  trains have. The modding docs don't explain that setting.
- **Pantographs** stay on the wire, which is drawn in yellow. The base leans with
  the roof. The arms swing back on the foot of the lower one and reach a few centimetres
  further, so the head stays level with its middle on the wire. A folded pantograph
  lies on the roof. **Lean with the body** shows how far the head would swing off the wire.
- For that a pantograph has to be split into parts, which the Pantographs tool does. One
  that isn't stays upright as a whole: in the `.mdl` it moves out to beside the leaning
  body, at the same place, and the roof moves under it. One that is one mesh with the body
  leans with it until the Pantographs tool has made it a part.
- **Tick the parts that lean.** Wheels and bogies always stay level.
- **Try it** leans the model in the 3D view before anything is saved.
- **Remove the tilt** puts the parts back.
- Pantographs that the Pantographs tool made rise go on moving, whichever of the two is
  set up first.

In the `.mdl`, the ticked parts go into two new nodes (`tilt_pivot` and `tilt_body`) that
carry an animation called `tilt`, and the model's script becomes the game's
`tilting_train.trf`, which plays it by speed and curve. Seats, lights, labels and
particles that sat on the root node move to `tilt_body`.

## Adding a pantograph

**Tools › Add or remove parts › Pantograph** (or `--pantograph`) puts a pantograph
from another vehicle on the open one.

1. **Choose a pantograph.** The list holds every vehicle of the game, your mods and
   the Mod Hub that has one. Click one to see it on the roof straight away; click
   another to swap it, in the same spot. If the vehicle has two, choose the front or
   the rear one.
2. **Place it.** Click the roof, or type its position and the height it stands at.
   *Turned round* points its arm the other way, and *Add a second one at the other
   end* adds a turned copy. **More options** has its size, exact angles, what it is
   attached to and the LODs it goes in.

What raises it comes along: its `pantograph` animation, and the wire heights it moves
between (`pantographMin` and `pantographMax` in `metadata.transformatorConfig`),
raised or lowered by as much as the pantograph was. Heights the model already has are
kept. Not tried in game yet.

Some vehicles don't use the wires at all. They have one fixed pantograph up and one
down, and swap them by the direction of travel and the place in the train. For those
**Show it** offers *Always up* (one raised pantograph, always there; the
usual choice for a vehicle with a single pantograph) or *As on its
vehicle*.

The yellow line in the 3D view is the game's overhead wire, and the panel says how far
the pantograph's head is from it as it was modelled. **Fit it to the wire next** opens the
Pantographs tool (below) on it once it's added.

![The Pantograph tab](docs/screenshots/pantograph.png)

## Labels, seats and entry points

**Tools › Labels and seats** (Ctrl+Shift+N, or `--labels`, `--seats` and
`--entry-points`) places these in the 3D view. Click where a new one goes. Click one
that is there to choose it, then drag it, pull its arrows, or turn it by its ring.
Shift-click chooses more, and Shift-drag draws a box round them. What is chosen can be
copied, put on the other side or at the other end, repeated at even distances, or
removed. The numbers can be typed too.

![Placing a label](docs/screenshots/labels-seats.png)

- **Labels** lie flat on the surface you click. Pull a corner to change the size. The
  panel sets what the label shows (line name, next stop, vehicle, company or station
  name), whether only the digits or only the letters of it, how it's lined up, what
  happens to a text that is too long, its colour, and whether it glows. **Lay on the
  surface** puts a label back on the bodywork after its numbers were changed.
- **Seats** are for passengers or for a driver. **Cut the model open** hides the roof, in
  the view only, so that the seats inside can be clicked. With **Fit to the seat I click**
  a person is set in front of the backrest and turned the way it faces. **Rows of seats**
  fills a coach at once: rows, distance, seats on either side of the aisle, and facing
  forwards, backwards or each other.
- **Drivers** of a train are only in the cab it is driven from. **Driving** says in which
  direction one is there, and by itself counts for every vehicle of the train alike. **Only
  in the leading vehicle** ties the driver to a part that the game shows only there, such as
  a headlight, or to a new empty one if the model has none. A vehicle with a cab at each end
  needs two drivers, one for each direction. If a model's drivers show in every vehicle, the
  panel says so and has a button that puts them right.
- **Entry points** are the ways passengers walk in and out. **Put one at each door** finds
  the doors by their opening animations. The file has no link between an entry point and
  a door, so when a door moves, its entry point has to be moved too.

Saving changes only the values that were changed and leaves the rest of the `.mdl` as it
was. Seats are only where people are seen: how many fit is the capacity in Model details.

The official docs leave some of this open. They don't say which way a seat faces or how
high it stands, so both were measured on finished vehicles: a seat's place is on the floor,
with the person facing its front. They don't say either whether `cargoEntry.seats` counts
from 0 or from 1, or what happens to passengers without a seat, and they don't describe
the entry points.

## Pantographs

**Tools › Pantographs** (Ctrl+Shift+U, or `--pantographs`) makes a stiff pantograph of the
open vehicle rise to the overhead wire and fold where there is none, or sets it to the
wire's height for good. It works on one that was just added and on one that was always
part of the model.

![The Pantographs panel](docs/screenshots/pantographs.png)

- **Pantograph** lists the parts named as one. If yours isn't there, click its arm in the
  3D view; it may be part of the body's mesh.
- **In game**
  - *Rises and lowers* splits it into base, arms, rods and head, each with an animation.
    A script beside the model plays them by the height of the wire, and still runs the
    script the model had. The game folder has to be set in Settings, because that script
    is read from it. A model can have four.
  - *Stays up* writes one fixed shape, with no script.
  - **Up when** says which way the vehicle has to run for it to be raised.
  - **Takes** is how long it goes from folded to raised, and back, when the vehicle
    changes direction: 1.5 seconds unless you choose another.
  - **Sparks** adds short flashes where the head touches the wire, more of them at speed
    and one as it comes up to the wire. In rain the flashes come up to twice as often, and
    fewer sparks fall from them and go out sooner. They are two particle emitters in the
    model. The 3D view doesn't show them.
- **Wire** says whether its raised head touches the overhead wire, the yellow line in the
  3D view. That height is set for you, whatever height the roof puts the base at. The
  wire's own height is read from the game's standard track (5.917 m above the rails).
  *Other heights* has the numbers. In the game the head follows the height of the wire it
  is under, also up to 0.6 m above the usual one if the arms reach that far, and it stays
  up where the wire is missing for no more than 25 m.
- **Try it** at the bottom moves it between down and up, or plays that.

The joints are found from the arms themselves. Loose pieces, such as a knuckle or a
spring, go whole with the part they sit on, and the thin rods beside the arms keep to
their own ends. If something comes apart or turns on the wrong spot, **Correct the arms…**
shows it from the side with every part in its own colour:

![Correcting the arms](docs/screenshots/pantographs-arms.png)

- *Joints*: choose the hinge, elbow or head, and click the pin it turns on.
- *Pieces*: choose a part, and click the pieces that belong to it.
- *Shape*: a diamond has two arms on each side of the head.

Saving puts the new meshes, animations and script in your mod, and the original meshes
stay as they are. All of a pantograph is then under one part of the model, which stands
raised at the wire when nothing moves it. Open the panel again to play it, change it or
correct it. **Undo** in the status bar takes it all back. A pantograph that has its own
animation isn't split: it only gets the script.

One saved by 7.1.6 or earlier keeps its slower movement and has no sparks until you press
**Save the changes** again. The sparks and the closer fit to the wire haven't been tried in
the game yet.

*Stays up* uses nothing but meshes, as the Recess Cutter does.

## The window

Laid out like TPF2's model editor: menus and the big **LIVERY WIZARD / VALIDATE /
SCREENSHOT** buttons along the top, the model tree (LODs → nodes → mesh and material
slots) on the left, details in the middle, problems at the bottom. Clicking a
problem's file opens that model. Selecting a material shows its textures by plain
name. Select one and press Ctrl+E to open it in your art app (set the command in
Settings).

### Discord

*Help › Settings › Discord* can show MCE on your Discord profile. It is off until you switch it
on, and then you choose what is shown: what you're doing, the names of the file and mod
(off until you tick it), the time, and a button to the GitHub page. MCE talks only to the
Discord on the same computer.

### Embellishments

*Help › Settings › Embellishments* has a switch for every animation. Changes show at once
and are saved as you click; none of them changes what the editor does.

- **Buttons:** small triangles that cross a button when you point at it or click it,
  or the earlier slanted stripes in its place.
- **Drop-downs and menus:** they roll down as they open, the highlight travels between
  rows, and the box of a drop-down rolls to the new choice. A drop-down stays open
  after a choice: click its box, click elsewhere or press Esc to close it.
- **Lists and panels:** the highlight moves to the row you pick, the Detail panel's
  lines fade in from the top, a sweep across changed panels (off to begin with),
  the sliding STATUS tag, and a flash on the results when Validate finishes.
- **3D preview:** the wireframe phase, the name plate (model name, contents, and how
  the whole mod last validated) and a ring that passes behind a loaded model (off to
  begin with). **Play model loading** shows them again.
- **Validation effect:** press *Validate* and rings of light turn on the ground and climb
  the open model while the whole mod is checked. A pillar of light then goes up, gold for
  a clean mod and violet for one with warnings. With errors the rings turn red and fall
  away as sand, and a warning sign shows above the model. The results don't wait for it.
  **Clean**, **Warnings** and **Errors** play each ending without validating.
- **Splicer effects:** each action of the *Model Splicer* plays its own effect over the
  piece, about a second long. A deleted piece falls away as sand, for example, a pasted
  one is built up behind a sheet of light, and *Attach to the body* sends a welding arc
  round the model at the join. The next click ends it.

![Embellishments](docs/screenshots/embellishments.png)

### Swapping a material's textures

Click any texture of a material (its name or its path) and a small file browser
opens right there in the details panel, already in the folder that texture sits
in, like the official model editor. Folders packed in the game's `.zip` archives
are listed as if they were plain folders. Click a file to see a preview (size and
the path that will be written), then **Use this texture**, Enter or a double-click
points the material at it. The browser can go up, jump to **This mod** or the
**Base game**, or pick a folder **Elsewhere…**; a file from outside the game and
your mods is copied into the material's `tex/` folder first. Paths are written the
way TPF3's own files write them: relative when the texture is beside or below the
material, `/…` elsewhere in the mod, `::/…` for the base game, `mod_id::/…` for
another mod. The old material goes to the editor's backups, **Undo** puts it back,
and the 3D preview reloads straight away. Materials in the base game, another mod or
the Mod Hub folder can be browsed but not changed: copy the model into your mod
first (Livery Wizard). Esc closes the browser.

![Swapping a texture](docs/screenshots/texture-swap.png)

### Decals

**Decals…** under the model's name (Ctrl+Shift+L, or the Tools menu) puts a logo,
number or any other picture on the model. Choose a PNG, JPG, WebP, BMP, TGA or DDS,
or drop one on the window. It starts as a flat square that is pressed onto the
model and cut to the shape of the surface underneath, live as you move it.

- Click the model to put it there, drag to move it, pull a corner to scale it, and
  drag the round handle to turn it. The panel has exact numbers.
- **Also on the other side** adds a copy that reads the right way round there.
- **Follow every panel and rib** hugs every bump. **One smooth sheet** goes over
  ribs and gaps like vinyl film.
- **Straight from the side** projects the picture level, so it stretches where the
  side curves into the roof. Untick it to wrap it around the curve.
- A decal across a door is split, so the door takes its piece along when it opens.
  To move a decal, set **Animation** back to **None (at rest)** first.
- Only surfaces that can be seen take the decal. Parts whose texture is clear there
  (a bodyside carrying on over a doorway, say) are looked through. The panel lists
  the parts it sticks to after **On:**.

To put the same decal in more places:

- **Copy here** saves a copy where the decal is now and keeps it in hand for the next
  spot. A saved decal you opened with **Change…** stays where it was. **Done** ends it.
- **Duplicate** saves the decal and goes on with a second one beside it, with the same
  settings.
- Both are also in the list of saved decals. There **Copy here** puts the copy in the
  middle of the view, so look at the new spot first.

Every copy is a decal of its own, with its own files, and can be changed or removed alone.

**Save to the model** writes a thin mesh per LOD, a material and two textures
(`decal_<name>…`) into the mod and adds them to the `.mdl`. Saved decals are listed in the
panel, where **Change…**, **Duplicate**, **Copy here** and **Remove** work on them later, and **Undo** takes the
last step back. Models outside your own mods can't be changed: copy them first.

#### Decal sheets

**Use a decal sheet…** opens one image with many logos or numbers on it. The sheet's
window outlines the separate pictures it finds. Click one to put it on the model, and
place it like any other decal.

- Drag a box to take any other part of the sheet. **Shift+click** adds a picture to the
  part already picked. The wheel zooms, and a right drag moves the sheet.
- **Join parts within** is how far apart letters or figures may be and still count as one
  picture. Lower it to pick single figures, raise it if a logo falls apart.
- While a decal is being placed, clicking another picture changes what it shows. It keeps
  its place and scale. For a saved decal, press **Change…**, then **Pick…** beside **Shows**.
- The sheet stays open after **Save to the model**. The next decal from it starts at the
  same scale as the last one, so numbers match in size.
- Sheets you used are listed under the button, also for other models.

A sheet works best with a see-through background. On one with a plain background the
pictures are still found, but the background comes along. Each decal gets a small texture
of its own with only its part of the sheet.

![Picking a number from a decal sheet](docs/screenshots/decal-sheet.png)

#### Nameplates, plaques and badges

**Make a nameplate…** in the Decals panel starts a solid plate with raised letters. Type
the name (lines after the first come out smaller), and choose the font, the outline
(square, rounded, oval, or letters only without a plate), the colours and the rim.

For a depot plaque or a badge, add its image as a decal and pick **Raised plate** at the
top. The plate takes the image's outline, so make what's around it see-through, and its
light parts stand out. **Stands out** switches that to the dark parts or to nothing, and
**Level** sets how light a part has to be.

- **Depth** is how far the plate stands off the bodyside, and the raised parts off the
  plate. **Metal** and **Shine** are set apart for the two.
- The plate is flat and leans with the side. Where the side curves away, its edges reach
  back to it. **Bend with the bodyside** curves the plate evenly along instead.
- **Fidelity** takes out triangles, with their number under it. Lower down, curves get
  coarser corners, but strokes keep their width, so letters stay readable. At 100 % the
  outlines are followed to about a pixel of the picture.
- It's one piece on the part of the model that most of it lies on, so it isn't split
  over a door.
- LODs after the first get a simpler plate without raised parts; its texture still shows
  them. Everything else works as for flat decals, **Change…** included.

Plates are real geometry in a solid `PHYSICAL` material.

#### The meshes

Decals and plates hold triangles only, with no many-sided faces and no corners halfway
along a neighbour's edge. What lies in one plane is joined first, so the model's own
triangles underneath leave no cuts, and a picture that isn't square is cut along its
outline. A plate's raised parts are cut out of its face and share their corners with it,
and each wall is made of four-cornered pieces, two triangles each. Flat faces get
only the few extra corners that keep splinters away; most triangles go into the outlines. Decals and plates from
before 7.1.0 keep their old mesh until you save them again (**Change…**, then **Save to
the model**).

![The triangles of a nameplate and a plaque, before and after 7.1.0](docs/screenshots/decal-mesh.png)

![A nameplate and a plaque at four settings of Fidelity](docs/screenshots/decal-fidelity.png)

![A nameplate with raised letters](docs/screenshots/nameplate.png)

Decals saved by 0.5.19 or earlier don't show in the game: save them again
(**Change…**, then **Save to the model**). Where one decal lies over another, give
the upper one a bigger **More → Gap**, or the game may hide it.

If a decal doesn't show in the game, place one on a flat part of the side and pick **More →
Save a test sheet here**. It puts eight numbered squares there, each made another
way, and a copy of the model's biggest part over the roof. Start the game once and
note the numbers it shows: the Decals panel says what each one is, and **Remove**
there takes the sheet off again. If a decal flickers, raise **More → Gap**; if it is
upside down, tick **Store the texture upside down**.

![Placing a decal](docs/screenshots/decals.png)

### Material types

**Materials…** by the model's name, **Tools › Materials…** (Ctrl+Shift+T) or
**Change type and settings…** on a selected material opens the Materials panel.

![The Materials panel](docs/screenshots/materials.png)

- **Change a material** picks any type the docs list, grouped as solid, glass, lit,
  skinned and other, with a sentence on what each is. The colour texture moves to the
  slot the new type reads (`map_albedo` for solid types, `map_albedo_opacity` for
  see-through ones), what the new type doesn't use is taken out, and trying one type
  after another brings it back. The panel says when a type needs something the meshes
  don't have, such as a second UV set, and how many other models share the material.
- **New material** starts from one of the model's materials or from nothing, and goes on
  the parts you tick, in every LOD. This is also how to change a material that belongs to
  the game or another mod: make a copy.
- **Textures** lists the slots of the type. **Choose…** opens the texture browser;
  **Plain one** makes a new texture in a neutral colour. The round arrow puts back
  the saved one.
- **Settings** has the same list, names and order as the game's own Materials Editor:
  albedo scale, alpha scale, alpha test, colour blend, dirt/rust and so on.
  **Albedo scale** has a slider and a number for each of red, green and blue, and
  **Lock values** keeps the three the same. Its sliders go to 2, as in the game; type a
  higher number in the box. The round arrow takes a setting out of the file, so the game uses its own
  values. Anything else in the file is kept as it is.
- **Template** under alpha test, dirt/rust and light receiver fills in the values that
  the game's editor offers there, such as Interior / Exterior Glass.

Nothing is written until you save, and Undo is in the status bar.

Which textures a type takes comes from the wiki's tables. With the game folder set, the
editor reads the game's own list instead (`base/content/rendering/*.mat.lua`), and the
names of the samplers inside each map, which the docs give for only five of them. A name
it finds nowhere is made up after the pattern of the others, and the panel says so.

### Copying and renaming models and materials

Right-click a model in the Models list, or a material of the open model, and pick
**Copy…** or **Rename…** (the open model also has **Copy…** / **Rename…** buttons
next to its name; Ctrl+D and F2 work on the selected material, else the open
model). Type a new name to keep it in the same folder, or a path below `content/`
(`vehicle/bus/red/body`) to put it somewhere else; the extension is added for you.
Before anything is written the window lists every change:

- **Rename** updates every path to the file in the whole mod (other models,
  materials, construction scripts), in the style each was written: relative stays
  relative, `/…` stays `/…`, `my_mod::/…` keeps the mod id.
- **Copy** leaves other files alone. Copying a material can also point the open
  model at the copy ("Use the copy in …", on by default), which is the quick way
  to give one vehicle its own material without touching others that share it.
- When the file lands in another folder, the relative paths **inside it** (a
  material's `tex/…`, a model's `mat/…`) are rewritten so they still find the same
  files.
- **A name that already exists** isn't refused or overwritten: the window offers
  **Use existing**, which points the same paths at that file instead (a rename
  repoints every user of the old file, a material copy only the open model). The
  old file stays unless you tick **Also delete …**.

Files that change are backed up first, a renamed file's old copy too, and
**Undo** in the status bar puts everything back. Only loose files of a mod you can
edit are offered, never the game or Mod Hub folders.

![Renaming a material](docs/screenshots/rename-material.png)
![Renaming to a name that already exists](docs/screenshots/rename-use-existing.png)

### Multiple units (train sets)

A multiple unit is a fixed train sold as one vehicle: a `.mu.lua` file next to its
cars' models (TPF3 modding docs, *Vehicles*). The Models list shows the open mod's
units under **Multiple units**; click one (or open a `.mu.lua` with Ctrl+O) and:

- the **3D preview shows the whole train**, front car first, every car placed
  right behind the one before, turned cars facing backwards;
- the left panel lists the **cars, front first**. **Forward / Turned** turns a car
  round (`forward = false`, like the ICE 1's rear power car), **Up / Down**
  reorder, **Copy** adds the same car again behind it, **Remove** drops it and
  **Open** opens that car's model. **Add a car** lists the mod's models (those in
  the unit's own folder first) or **Browse…** for any `.mdl`; cars are written
  relative to the `.mu.lua`, the way the docs show;
- **Name**, **Description**, **Filter tags** and **Store group file**
  (`groupFileName`) are the store fields;
- each car says whether it's **sold only in units** (`multipleUnitOnly` in its
  `.mdl`) with a button to switch it, and whether it's **reversible**; the panel
  says if the first and last car allow the train to drive both ways;
- **Save** rewrites only what changed: comments and anything else in the file
  stay, and the old file is backed up. If the file changed on disk meanwhile you
  get **Save anyway** or **Reload from disk**.

**New multiple unit…** (under the list) asks where to save a new `.mu.lua`;
right-click a model → **New multiple unit from this car…** starts one beside it
with that car at the front. **Validate** (F5) checks that every car of every unit
exists.

![A multiple unit: the whole train in the preview, its cars on the left](docs/screenshots/multiple-unit.png)

### Edit model window

**Edit…** (next to Copy/Rename above the open model, in the Tools menu as **Model
details**, or Ctrl+M) edits what's in the `.mdl` without opening the file. Its
first two tabs and the last share one **Save** and one **Undo**:

- **Details**: name and description, first and last year, store group, price, running
  costs, lifespan, top speed, weights, engines (type, power, tractive effort; add and
  remove), capacity and cargo of every compartment, loading speed, comfort, track and
  road types, noise and pollution. Ships and aircraft show their own values. Speeds are
  in km/h, power in kW, lifespan in years. **Auto** lets the game work a value out
  (`-1` in the file); an empty box means the value isn't in the file.
- **Particles**: the emitters of `metadata.particleSystem`, with every key the TPF3 wiki
  lists: node, position, amount, lifetime, speed, size, opacity and colour over a
  particle's life, rotation, textures and more. **Copy** and **Paste** carry an emitter
  from one model to another, with its texture paths fixed. The preview marks each
  emitter on the model, with an arrow for its speed; it doesn't draw the particles.
- **All values**: every value in the file as a tree, with a search box. **…** on a row
  adds, duplicates or removes values.

If the name is a translation key that the mod's `strings.json` has, the texts there
are edited, one per language. **Give this model its own text** writes the name in the
`.mdl` instead. If the key isn't in the mod's `strings.json`, typing over it replaces it.

Models of the game, the Mod Hub and packed mods open read only (**Details…**), to look
up values or copy an emitter. `tpf3-model-editor <model> --edit-model`, `--particles` and
`--all-values` open the window directly.

![The Details tab](docs/screenshots/model-details.png)
![The Particles tab](docs/screenshots/model-particles.png)

The other tabs are the editing tools of the official Model Editor that a reskin needs,
and save at once:

- **LODs**: `visibleFrom` / `visibleTo` per LOD and the texture LOD flag
  (`textureLodBase`); gaps between LODs are pointed out;
- **Bounding box**: the `boundingInfo` numbers, and **Recalculate**, which measures
  every mesh of every LOD (and, ticked by default, the lights);
- **Nodes**: a node's transform as move / rotate / scale;
- Materials have a panel of their own, see [Material types](#material-types).
- **Store group**: `groupFileName`, and **Make a menu model for a new group**, which
  copies the model to `<name>_group.mdl`, sets the copy to never be sold
  (`multipleUnitOnly = true`, no `groupFileName`) and points this model at it.

Every save backs the old file up first.

Options → Rendering also has **axle, wheel, bogie, fake bogie, cargo bay and cargo
slot** locators, **Tangents** and a 1.8 m **Reference figure**; Config has **colour
blend** colour, **dirt** and **rust** sliders, the **passenger/cargo** fill level and
**Auto LOD** (with a LOD scale); Environment has **Time of day**.

![The Edit model window over the preview, with the new locators on](docs/screenshots/edit-model.png)

### Parts: removing and adding

**Parts…** above the open model (Tools menu, Ctrl+Shift+P) takes bits off a model and
puts bits of other models on it. Click things in the 3D view; hold Shift for several.

**Remove parts**

- **Whole parts**: nodes of the model, such as a headlight unit. They go from the
  other LODs too, along with their light sources and labels. A part that seats, axles
  or doors refer to is emptied instead of removed, so nothing points at a missing name.
- **Loose pieces**: something fused into a bigger mesh, as long as it isn't joined to
  its surroundings. A copy of the mesh without the piece is written beside the model
  (`msh/<name>_cutN.msh` and its `.blob`); the old mesh stays. This only cuts the LOD
  on screen: pick another in the LOD box and cut there too.

**Add parts**

1. Choose any model of your mods, the Mod Hub or the game, or **Use this model** to
   duplicate something.
2. Tick the parts, e.g. headlights or shoe gear.
3. For a light cluster, set up its lights. A window shows the part head on, with a light
   on every round lens it could find; drag them into place, or add headlights, marker
   lights and taillights yourself. It opens by itself for a part named like a lamp.
4. Click the spot. A blue ghost shows where it lands; the numbers fine-tune it.
   **Other side too** and **Other end too** add turned copies, with the light events
   changed to match the end they face. The part attaches to what you clicked, so shoe gear on a bogie
   turns with it.

Each light becomes a glowing disc on its lens (`msh/lamp_*.msh`, `mat/lamp_*.mtl`), and a
headlight also gets a beam in `lightSourceList`. On trains, headlights and marker lights
are lit at the leading end and taillights at the last end, whichever way the train runs.
The Lights tool (below) changes them later, or adds one without a part.

![Setting up the lights of a light cluster](docs/screenshots/parts-lights.png)

Materials, animations and light sources come along. Parts are pointed at, not copied:
a part from another mod makes that mod a dependency (added to `mod.json`), so ask its
author before publishing. Every change is backed up and **Undo** in the status bar
reverses it.

Not possible yet: skinned or script-driven parts, true mirroring (copies are turned),
and taking a fused piece out of another model.

![Removing headlights](docs/screenshots/parts-remove.png)
![Adding a part from another model](docs/screenshots/parts-add.png)

### Lights

**Tools → Lights…** (Ctrl+Shift+H, or `--lights`) adds lights to the open model, changes
the ones it has, and lights its inside. The 3D view shows them while you work, with what
they shine on; **Show it at night** darkens it.

1. **Add a light, or choose one.** Headlight, marker light and taillight have a lamp to
   place on the outside. Saloon light and cab light only light the inside. The list holds
   the lights the model has; clicking one in the 3D view chooses it too.
2. **Place it.** Click the model where it goes. The arrows move it, and a lamp slides over
   the surface it's on. A new light can go on the other side and the other end as well,
   with the events for that end of the train.
3. **Its lamp.** *Halogen* is a bulb in a faceted reflector, *LED matrix* a grid of as many
   points as you like, *Plain* an even glow. Round or square, in any size. The lens and
   housing are a second part, which is there when the light is off.
4. **The light it casts.** A beam, a ball or a tube, with its strength, reach, width and
   direction, for everything outside or only the inside.
5. **Colour and when it's lit.** By the end of the train and its direction, and on road
   vehicles by braking and the indicators; in the dark, all day or between two hours.

![A headlight with an LED matrix](docs/screenshots/lights.png)

Interior lights shine only on materials whose `lightMask` has the interior bit (32).
**What interior lights reach** lists the materials of the mod and sets that for each:
*Outside*, *Inside* or *Both*. It changes the `.mtl`, so every model that uses it follows.

**Save the lights** writes them into every LOD, with new files beside the model
(`msh/lamp_*`, `mat/lamp_*`). The parts and materials the lamps had stay as they are.
**Undo** in the status bar takes it all back.

Good to know:

- A lens that is part of a larger mesh isn't in the list. Put a new light over it, without
  the housing.
- TPF3's docs have no event for lights that come on when the doors open.
- The docs don't say which way a tube lies. It's written along its local X, the way beams
  point.
- The strength in the 3D view is an estimate. Judge it in the game.

### Sound sets

**Tools → Sound sets…** (Ctrl+Shift+S) edits what a vehicle sounds like. A sound set is
a `.snd.lua` file that says which sounds play and when; a model names its set in
`metadata.soundConfig.soundSet`. The list on the left has the sets of the open mod, of
the other mods and of the game, and marks the one the open model uses.

- **Copy into this mod…** copies a set of the game or of another mod, so that it can be
  changed. It plays the original's sound files until you choose others.
- **New sound set…** starts an empty one.
- **Use on this model** writes the set's name into the open `.mdl`.
- **Add a sound** adds a loop, an event (horn, doors and so on), brakes, wheel squeal,
  rail joints, or one of the game's ready-made engines. Each sound opens to show its
  sound files, reference distance, and what its volume and pitch follow. Volume and pitch
  curves are edited by dragging their points or typing the numbers.
- **Choose…** takes a WAV, OGG, MP3, FLAC or AIFF file into the mod, converted to what the
  game needs: WAV, mono, 16 bit, 48,000 Hz.
- **Play** plays one sound file. **Test drive** plays the loops together as the vehicle
  pulls away, runs and slows down. It is the editor's own estimate, without brakes,
  squeal, rail joints, ready-made engines or scripts.

**Save** rewrites only the sounds that changed, and backs the old file up first. Sounds
added by code the editor doesn't know, such as a loop, are kept but not listed. A set not
built with the game's `soundsetutil.lua` can only be opened in a text editor.

![The Sound sets window](docs/screenshots/sound-sets.png)

### Asset menus

**Tools → Asset menus…** (Ctrl+Shift+A, or `--asset-menus` on the command line) edits what
the open mod has in the game's asset menus: the tabs of things to place by hand, such as
Landscaping › Vehicles. The list on the left has the mod's entries by tab.

- **New entry…** starts with the model that is open. **Add models…** adds others from this
  mod or another. With more than one, the game's Settings panel has a button for each, with
  the model's side icon on it. If one has no side icon, the panel lists their names.
- **Shown in** sets the tab, the filters and the order. An entry can be in several tabs.
- **From the side icons** makes the entry's picture out of its first three models.
- **Snaps to nearby tracks** is on for trains, and makes the entry an `ASSET_TRACK`.
- **Lights…** adds a variant with other lights: only the tail lights lit (dead), the head
  lights and bodyside indicator lights lit (live), or any you tick. The variant is a copy of
  the `.mdl` beside the entry. It shares the original's meshes and textures and isn't for
  sale in the Vehicle Store. Changes to the original later on don't reach it.
- **New tab…** makes a tab or a filter of your own.

An entry is a `.con.lua` file and a `.script.lua` file that places the picked model. Entries
written by hand can be edited too. If their models are chosen by code, only the name,
picture, tabs and filters can be changed here. Trees, rocks and other models that carry
`menuCategory` in their own `.mdl` are listed as well.

![The Asset menus window](docs/screenshots/asset-menus.png)

### Mod details (name, description, creators)

**Mod details…** above the Models list (or right-click a mod in the Mods list,
Tools menu, Ctrl+I) edits what players see of a mod, kept in `_metadata/modinfo.json`:

- **Name** and **Summary**, with TPF3's limits (32 and 100 characters) counted;
- **Description**; when the mod has a `description.html` that file is edited, since
  the game shows it instead;
- **Creators**: add, remove and reorder them, each with a role;
- each translation the mod already has, picked at the top;
- **Mod Hub tags**: the categories the Mod Hub lists the mod under.

Only the fields you change are written: mod.io ids and everything else stay.
The old file is backed up, and **Undo** in the status bar puts it back.

![The Mod details window](docs/screenshots/mod-details.png)

### What Validate checks (from the official TPF3 docs)

Besides missing files and paths, **Validate** runs the rules in the official
[TPF3 modding docs](https://tf3-docs.transportfever.net/en/guides/model-editor.html):

- `fakeBogies` has one list per LOD (empty lists allowed) or is empty;
- seats, cargo bays, load indicator slots and labels name nodes that exist, and
  node names are unique within each LOD;
- every compartment has `loadConfigs`, capacities aren't negative, and each
  cargo entry's load indicator and seats exist;
- `_UV1_` materials sit on meshes with `uv1`, `SKINNING_*` materials on meshes
  with joint weights, and skinned nodes use skinned materials;
- animations (`.ani` files and inline keyframes) have as many times as matrices,
  at least one keyframe, and start at 0;
- the bounding box encloses the lights;
- parts at the body are attached to it, and don't hang from the vehicle itself beside
  it, where the game would leave them behind on slopes; **Fix** attaches them;
- wheels go by the names the vehicle lists, or the game doesn't turn them, and round parts
  on the road that a road vehicle doesn't list are named; **Fix** renames or lists them;
- doors have their animations in the near LODs too, and all-door openings aren't mixed with
  doors of one side, which on road vehicles and ships keeps them shut; **Fix** mends both;
- the script that turns wheels and opens doors exists, and paths to the game's own files
  start with `::`, as the game looks for them in the mod otherwise; **Fix** adds it;
- mods that this one needs are listed in `mod.json` with all the fields that published mods
  write, as the game can leave a mod out of its list otherwise; **Fix** completes them;
- paths to the files of other mods and of the game say whose they are, in models, materials,
  sound sets, sets of vehicles and scenery: `kit::/vehicle/…` and `::/vehicle/…`; **Fix**
  adds it;
- files borrowed from other mods are followed down to their own materials, textures and
  sounds, which may be missing or come from yet another mod;
- no two mods need each other, and no two folders side by side hold the same mod;
- those mods, and the ones they need in turn, are where the game looks for mods, in a
  revision that `mod.json` accepts. The game also wants them switched on in its mod list,
  which MCE can't see;
- a model's sound set exists, and so do the sounds in it; sounds are mono, 16 bit,
  48,000 Hz WAV files;
- label fonts are Lato or Noto (others crash the game);
- `mod.json` doesn't set `severityRemove` to `"None"` for a mod that adds models,
  and a texture-only mod is told about `"cosmetic": true`.

### Mod.io, consoles and speed

Validate also notes what Mod.io will probably object to when you upload a mod, by the
[technical requirements](https://wiki.transportfever3.com/doku.php?id=modding:general:guidelines)
on the TPF3 wiki. They are marked `MOD.IO` or `CONSOLE` in the Problems list, don't count as
errors or warnings, and never stop you from saving or exporting:

- the mod is over 500 MB unpacked;
- program files, scripts such as `.bat` and `.sh`, and working files such as `.psd` and `.fbx`;
- names with capitals or spaces, and text files that aren't UTF-8 without BOM;
- textures that aren't `.dds`, or whose sides aren't powers of two;
- a mesh over 256 KB in the farthest LOD;
- no `severityRemove`, description, tags or cover, or a cover that isn't 1920 x 1080 or is over 8 MB;
- for consoles: shaders, and scripts, as mods may not change the basic gameplay there.

**Meant for**, on the right of the Problems list and wherever a new mod is made, decides
which of them a mod gets: *Mod.io and consoles*, *Mod.io, PC only* or *Just for me*. The choice
is kept in the editor's settings and not in the mod.

Click a count above the Problems list, such as *2 for Mod.io*, to list only those, and again to
list everything.

The draw calls of every LOD stand in the corner of the 3D preview. Each different pair of a mesh
part and a material counts once, and skinned meshes and sorted materials once for every copy. The
wiki calls this a rough sum. Notes marked `SPEED` name models that go past what its
[Best Practices](https://wiki.transportfever3.com/doku.php?id=modding:general:bestpractice)
aim for, mostly in the farthest LOD. Models that only borrow their meshes, as repaints do,
get none.

`tpf3me validate <mod> --for consoles` (or `modio`) lists the same notes.

The menus along the top are a short list with a panel beside it. The panel says
what the command you point at does, and gives its shortcut:

![The Tools menu](docs/screenshots/tools-menu.png)

**Ctrl+K** opens the command menu: type part of any command's name. Every shortcut
can be changed in Settings → Keyboard shortcuts.

| Command | Default |
|---|---|
| Command menu | Ctrl+K |
| New mod | Ctrl+N |
| Open model / mod folder | Ctrl+O / Ctrl+Shift+O |
| Copy / rename model or material | Ctrl+D / F2 |
| Materials | Ctrl+Shift+T |
| Mod Hub mods | Ctrl+Shift+M |
| Staging areas | Ctrl+Shift+G |
| Livery Wizard | Ctrl+L |
| Mod details | Ctrl+I |
| Add or remove parts | Ctrl+Shift+P |
| Model Splicer | Ctrl+Shift+X |
| Recess Cutter | Ctrl+Shift+W |
| Tilt | Ctrl+Shift+K |
| Pantographs | Ctrl+Shift+U |
| Labels and seats | Ctrl+Shift+N |
| Lights | Ctrl+Shift+H |
| Sound sets | Ctrl+Shift+S |
| Asset menus | Ctrl+Shift+A |
| Validate | F5 |
| Problems list | Ctrl+J |
| Open texture in art app | Ctrl+E |
| Settings | Ctrl+, |

Help › Settings (game folder, mods folders, Mod Hub folders, both staging areas, your name, art app, shortcuts) are saved to
`~/.config/tpf3-model-editor/config.json`. The game folder is found automatically in
the usual Steam locations, including Flatpak Steam.

If the editor crashed last time, a banner shows the crash log's path with an
**Open log** button and **Report it…**, which puts the log in a bug report.

## What changed

Help → Changes by tool (`--changes`) lists the changes made to each tool, by version, and searches them.
Pick a tool to see only its changes; **Show it** opens the tool.

A tool that is new or has changed since the version you had carries a mark until you use
it, and its card in the menu says what changed. **Clear the marks** in the window takes them
all off. Fixes don't mark a tool, and nothing is marked after a first install. The marks are
kept in `~/.config/model-editor-goty/model-editor.changes.json`.

When an update is out, **What's new** in the update bar rolls down the notes of every
version between yours and the new one, before you install it.

![The Changes by tool window](docs/screenshots/changes-by-tool.png)

![The notes of an update, rolled down from the update bar](docs/screenshots/update-notes.png)

All of this comes from [CHANGELOG.md](CHANGELOG.md). **A new version needs its notes at the
top of that file**; a test fails without them. When the release is published, its page on
GitHub is filled in from the same file (`packaging/release-notes.sh`), and that page is
where older copies of the app read what is new.

The editor and Malen share one version number. To make a new version, set it in both
`Cargo.toml` files and add notes to both `CHANGELOG.md` files, also for an app that didn't
change. `packaging/check-versions.sh` stops the release if the numbers differ.

## Reporting a bug

Help → Report a bug (`tpf3-model-editor --report-bug` opens it directly) writes a bug
report, or an idea, for this project's
[GitHub issues](https://github.com/TheQuartzite/Model-Editor-GOTY-Edition/issues).
Give it a title and say what went wrong. The editor adds its version, your system's
details and, if you leave them switched on, the last things you did and the crash log.

![The Report a bug window](docs/screenshots/report-bug.png)

- The right side shows the whole report. GitHub issues are public, so home folders,
  user names in paths and Steam account numbers are taken out of it.
- **Continue on GitHub** opens the new issue page with the report filled in. Nothing is
  posted until you press **Create** there, and the editor itself sends nothing. A report
  too long for a web address is copied instead, to paste on that page.
- Posting needs a GitHub account. Without one, **Copy the report** and send it another way.

## Command line

```sh
cargo build --release
./target/release/tpf3me validate ~/path/to/my_mod --game ~/.steam/steam/steamapps/common/"Transport Fever 3" --mods ~/path/to/mods
./target/release/tpf3me inspect ~/path/to/my_mod/content/vehicle/bus/bus.mdl
```

`--game` and `--mods` can also come from `TPF3_GAME_DIR` and `TPF3_MODS_DIR`
(colon-separated). Exit code is 1 when there are errors.

## What the validator checks

- `mod.json`: present, valid JSON, `modId` (a-z, 0-9, `_`), `revision`, every dependency has a valid `modId`.
- `_metadata/modinfo.json`: present, `name` ≤ 32 characters, `summary` ≤ 100.
- File names under `content/`: lowercase, no spaces or odd characters, path under 100 characters.
- Every `.mdl`: readable, `version = 2`, at least one LOD, each mesh and its `.msh.blob`
  exist, material count matches the mesh's parts (when the `.msh` index is readable),
  every material exists.
- Every `.mtl`: readable, has a `type`, every texture exists. A missing `.dds` with a
  `.tga` beside it is a warning, since runtime TGA conversion is undocumented.
- Any reference into another mod (`mod_id::/...`) must be listed as a dependency.
- Materials and meshes nothing uses are noted.

All problems are reported in one pass, errors first, each with file and line.

## Layout

```
model-editor/
  crates/tpf3-formats/   library: Lua data files, paths, mod.json, validator, safe saving,
                        mesh/texture reading and model assembly for the preview,
                        dependencies (deps.rs), clean export (export.rs), removing and
                        adding model parts (parts.rs), pantographs (panto.rs, rise.rs), labels, seats and
                        entry points (places.rs), lights (lights.rs), sound sets (soundset.rs)
                        and sound files (audio.rs), asset menus (asset_menu.rs) and
                        copies with other lights (asset_lights.rs)
  crates/tpf3me/         command-line tool
  crates/editor/        the window (egui), Livery Wizard screens, 3D preview (OpenGL)
  flatpak/              Flatpak manifest, desktop entry, icon, build script
```

### How files are edited

`.mdl` and `.mtl` files are Lua. The editor never runs them. It reads the table that
`data()` returns and remembers the exact position of every value, so an edit (say,
changing a material path) replaces just those characters. Comments, formatting and
any helper code stay exactly as they were. Values it can't interpret (maths, calls
into helper modules) are kept untouched.

### Paths

| Written as | Means |
|---|---|
| `mat/body.mtl` | relative to the file, in the same mod (`mat/` is just a folder) |
| `/vehicle/bus/bus.mdl` | from this mod's `content/` |
| `::/shared/glass.mtl` | from the base game's `content/` |
| `some_mod::/vehicle/x.mdl` | from mod `some_mod`'s `content/` |

`path::rebase_for_copy` turns a reference in a copied file into one that still points
to the original, e.g. `mat/body.mtl` in someone's bus becomes
`someone_bus::/vehicle/bus/mat/body.mtl` in your repaint. The Livery Wizard
uses it for every path it copies.

### Saving

`write::WritePlan` shows what will change (new, modified, unchanged) before writing,
refuses to overwrite unless allowed, backs up anything it replaces, writes each file
atomically (temp file + rename), and refuses to write inside protected folders such as
the game install.

### Crash logs

On a crash, a log goes to `~/.local/state/tpf3-model-editor/crashes/` with the full
backtrace, the last 200 actions, the open files, and system details (OS, kernel,
Wayland/X11, Flatpak, GPU and driver). Run `tpf3me crash-test` to see one.

## Not done yet

- `.msh`/`.msh.blob` files are written for decals and for loose pieces cut out (see
  Parts). TPF3 loads the decals and a body cut with the Recess Cutter; a mesh with a loose
  piece cut out hasn't been seen in the game yet. Repaints
  don't change meshes. The layout (float attributes, a separate `uint32` index list per
  attribute, offsets and counts in bytes) comes from shipped files, not official
  docs.
- Particles: the wiki doesn't show how a random amount is written inside a vector such as
  `velocity`. Existing ones keep their form; a new one is written with one amount per
  axis, which hasn't been tried in the game.
- Icons: the store picture's size (512 × 288) is a guess, and the camera angles,
  lighting and track strip are matched by eye to the official editor's output. Buses, trucks, ships and planes
  use the rail height (112 px) until a base game icon of theirs is checked.
- The Flatpak manifest hasn't been built on Bazzite yet. If `./flatpak/build.sh`
  fails, the error output is what's needed to fix it.
- The 3D preview has been checked against a real shipped TPF3 model (an asset, not a
  vehicle), whose decals read correctly without **Flip textures**. Animations were
  only checked on made-up keyframes.
- DDS formats the preview can't decode yet (BC6H, a few rare uncompressed ones)
  are listed as problems; that part is drawn plain grey.
