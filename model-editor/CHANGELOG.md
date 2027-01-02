# What changed in Modular Creation Engine

It was called TPF3 Model Editor up to 7.0.4, and older notes use that name.

The app shows these notes in Help › Changes by tool, beside the tools, and before an update.
Each release's page on GitHub is filled in from here too.

A line is `- **Kind · Tool · Title.** Text`. The kind is New, Changed or Fixed. The tool is
the name the app lists it under. Say precisely what the change does, in at most 170
characters. The version at the top must be the app's own: a test checks it.

## 7.1.7 (2027-01-02)

- **Fixed · Dependencies · Whole entries in mod.json.** MCE left out fields that published mods write, and a mod with such an entry could vanish from the game's mod list. All are written now.
- **New · Validate · Dependencies in every file.** Finds paths without the other mod's id in models, materials, sound sets, vehicle sets and scenery. Fix adds the id.
- **New · Validate · What borrowed files need.** Follows files of other mods down to their textures and sounds, and names any that are missing or come from a further mod.
- **New · Validate · What the game checks.** Names needed mods that aren't installed where the game looks or have the wrong revision, mods that need each other, and ids used twice.
- **New · Validate · Fix for dependencies.** Completes the entries in mod.json and adds the mods whose files yours uses but doesn't list.
- **Fixed · Dependencies · Added by every tool.** Choosing another mod's sound set, texture or vehicle wrote its path but didn't list the mod. Typing a path in Edit model did the same.
- **Fixed · Dependencies · mod.json from Windows editors.** One saved with a byte order mark, as some editors do, couldn't take a dependency.
- **Fixed · Mods list · Scripts of a copied mod.** Copy to edit with a new id left the old id in its .tl scripts.
- **New · Pantographs · Sparks.** Short flashes where the head touches the wire, more of them at speed. In rain there are more flashes and fewer falling sparks.
- **Changed · Pantographs · Faster.** They take 1.5 seconds to rise or fold when a train changes ends, instead of 4. Set another time under Takes.
- **Changed · Pantographs · Closer to the wire.** The height is read at the head itself, follows wires up to 0.6 m higher, and stays up over gaps of up to 25 m.
- **Changed · Pantographs · Models saved before.** They keep their slower movement, without sparks, until you press Save the changes in Pantographs.
- **New · Touch screen · Steam Deck and touch screens.** Two fingers move and zoom a view. Buttons and handles grow once you touch the screen, or from the start on a Deck.
- **New · Touch screen · Touch bar.** Has buttons for moving and zooming with one finger, as Steam's Gaming Mode passes on only one. Settings › Touch turns it on or off.

## 7.1.6 (2026-12-28)

- **New · New mod · Start an empty mod.** Asks for a name and writes the mod's folder, mod.json and modinfo.json. In File, above the Mods list, or Ctrl+N.
- **New · New mod · Where to begin.** A mod without models offers Import FBX and the Livery Wizard, which both put their model in it.
- **New · Validate · More than vehicles.** Stations, scenery, tracks, bridges, tunnels, ground and grass: names every model, material, texture, script or picture they point to that isn't there.
- **New · Validate · Scripts in mod.json.** Says so when mod.json tells the game to run a script that the mod doesn't have.
- **New · Add or remove parts · Mod.io numbers.** Borrowing from a Mod Hub mod writes its Mod.io number to modinfo.json, so Mod.io links it. Other tools that borrow do the same.
- **Fixed · Dependencies · Mods with revisionMax -1.** Published mods write -1 for "no limit". MCE couldn't read their mod.json, so what they need went unlisted.
- **Fixed · Add or remove parts · Parts from other mods.** Adding one to a mod with revisionMax -1 in its mod.json stopped with an error. The dependency is now added.
- **Changed · Dependencies · Mods named only in scripts.** They count as optional, since scripts often do without them, and an export no longer makes them required.
- **Fixed · Labels and seats · Drivers only in the leading cab.** With vehicles coupled together, every cab had a driver. New ones are only in the cab the train is driven from.
- **New · Labels and seats · Drivers already placed.** Says when they show in every vehicle of a train. Only in the leading vehicle puts them right, for either end.
- **Fixed · Labels and seats · Cut the model open.** It left the roof in place in the 3D view. It hides everything above the height you set again.
- **Fixed · Livery Wizard · Your mod.json is kept.** Adding a livery to a mod whose mod.json MCE couldn't read replaced that file with a new one. It now stops and says why.
- **Fixed · Model Splicer · Pasted wheels turn.** The game turns only the wheels a vehicle lists. Wheels pasted from another vehicle are now listed, so they roll, and front ones steer.
- **Fixed · Model Splicer · Doors of two vehicles.** One door that opens on one side kept all-door openings shut in the game. Those now open at stops on either side.
- **New · Validate · Wheels and doors that won't move.** Finds wheels a vehicle doesn't list or lists under another name, and doors that lost their animations. Fix puts them right.
- **Fixed · Livery Wizard · The script that moves the parts.** Liveries kept its path as it was in the original, so their wheels and doors could stand still in the game.
- **New · Validate · Paths into the game without its ::.** A copied vehicle that names the game's files without :: has no moving parts or sound in the game. Fix adds it.

## 7.1.5 (2026-12-27)

- **New · 3D preview · Draw calls.** Shown for every LOD in the corner of the 3D view. Point at them for the triangles of each LOD.
- **New · Validate · Notes for Mod.io and consoles.** Lists what they will probably object to, by the TPF3 wiki's rules. They are only notes, and never stop you from saving or exporting.
- **New · Validate · Notes for speed.** Names models whose far LODs have too many draw calls or triangles, or whose lights reach over 32 m, with what the wiki aims for.
- **New · Validate · Meant for.** Mod.io and consoles, PC only, or just for you: decides which notes a mod gets. Choose it in the Problems list, or when you make a mod.
- **New · Validate · List one kind.** Click a count above the Problems list, such as 2 for Mod.io, to list only those. Click it again to list everything.
- **New · Mod details · Mod Hub tags.** Choose the categories the Mod Hub lists your mod under.
- **Fixed · Livery Wizard · A tag the Mod Hub knows.** New liveries were tagged Repaint, which it doesn't have. They now get their vehicle's kind, such as Locomotive.

## 7.1.4 (2026-12-27)

- **Fixed · Decals · No see-through rim in the game.** On bodysides of a see-through material type, soft edges showed the scenery. Open a decal with Change and save it to fix it.
- **Changed · Decals · New test sheet.** Eight soft-edged discs, each drawn another way, to see in the game which one suits a model. It is under More.
- **Fixed · Tilt · Moving pantographs follow the lean in the game.** They stood swung to one side at all times. Open Tilt and save each model again to put it right.
- **Changed · Tilt · Says when a saved pantograph needs an update.** The Tilt panel shows it for a model whose pantographs an earlier version set up.

## 7.1.2 (2026-12-26)

- **Fixed · 3D preview · Less memory after opening models.** On Linux, memory a model needed while loading goes back to the system once it is shown. Before, the app kept it.
- **Changed · 3D preview · Normals and Tangents lines on demand.** They are made when you tick them, which takes a moment, and no longer use graphics memory while they are off.

## 7.1.1 (2026-12-26)

- **Fixed · Model Splicer · Pieces stay with the body.** A pasted piece now hangs on the body, which the game sets on its bogies. Before, it could part from it on slopes and in curves.
- **New · Model Splicer · Attach to the body.** Shown when a piece pasted earlier hangs beside the body. It attaches the piece without moving it.
- **New · Validate · Parts that aren't attached to the body.** A warning names them, and Fix attaches them all, keeping a backup.
- **Changed · Add or remove parts · Attach to starts at the body.** Added parts go along with it on slopes and in curves, unless you choose another part.
- **New · Decals · Fidelity for raised plates.** A slider that takes triangles out of a nameplate or plaque: curves get coarser, letters stay readable. The count shows under it.
- **New · 3D preview · Validation effect.** Validate plays rings of light round the model: gold if the mod is clean, violet for warnings, red for errors. Settings › Embellishments.
- **New · Model Splicer · Effects.** A short light effect over the piece when you copy, cut, delete, paste, move, shorten, add a wall or attach. Settings › Embellishments.
- **Changed · Tilt · The pantograph's head stays centred.** The arms swing back on their base as the body leans, so the wire keeps to the middle of the head. Open Tilt and save a model again.
- **Fixed · Tilt · No gap below the head.** At a full lean the head no longer slides away from the arms of a narrow pantograph.
- **Changed · Menus · Settings is in the Help menu.** It was at the foot of the Tools menu. Ctrl+Comma still opens it.
- **Changed · Mods list · Full names above the model panel.** The model's name has its own line and the buttons below are one size. Long names lose their middle; point at them for all of it.
- **Fixed · Menus · Narrow windows.** The command search no longer covers the menus, and the rows above the 3D preview wrap instead of running off the edge.
- **Changed · Livery Wizard · One panel beside the 3D view.** It replaces the four-step window and works on the open vehicle: tick what to repaint, name it, create.
- **New · Livery Wizard · Textures copied to paint over.** A ticked material gets a copy of its original texture in your mod, opened in your art app. A painted file can be used instead.
- **New · Livery Wizard · Copy just the model.** With nothing ticked, only the model goes into your mod, ready for new decals or parts. Works for base game vehicles too.
- **New · Model Splicer · Move single parts.** The Move tab takes one door, window or bogie by a click and moves it about the vehicle. Doors keep their animations, bogies their wheels.
- **New · Model Splicer · Copies and swapped bodyside.** Place a copy instead, or let the bodyside round a door or window change places with the one at the new place.
- **Changed · Model Splicer · Grouped parts lists.** Parts are listed by kind, such as Doors or Interior, with one tick for each group. "Cut or copy" is now called "Cut".
- **Fixed · Add or remove parts · Node numbers.** Seats and other details that name a part by its number stay with that part when parts are added or removed.
- **New · Labels and seats · Place them in the 3D view.** Add, move, turn, copy and remove labels, passenger and driver seats and entry points. Tools menu, Ctrl+Shift+N.
- **New · Labels and seats · Rows of seats, doors.** Fills a coach with rows of seats at once, and puts an entry point at each door.
- **Changed · 3D preview · Label numbers.** Click a label's number to change that label in Labels and seats. It used to open All values.
- **New · Lights · Add a light on its own.** Headlight, marker light or taillight, placed by a click on the model, with copies for the other side and the other end.
- **New · Lights · Halogen, LED matrix or plain.** Choose the lamp's look, shape, size, colour and number of LEDs, with or without a lens and housing.
- **New · Lights · Change the ones it has.** Click a light to move it, turn it, give it another look, or set its beam, colour, and when it's lit.
- **New · Lights · Light the inside.** Saloon and cab lights that stay inside, and a list to set which materials of the mod they reach.
- **New · Lights · See them before you save.** The 3D view shows lamps, beams and what they shine on, by day or at night.

## 7.1.0 (2026-12-25)

- **Changed · Updates · New name: Modular Creation Engine.** MCE for short. It was called TPF3 Model Editor. Your settings, staging areas, clipboard and recent files stay as they are.
- **New · Decals · Copy here.** Saves a copy where the decal is now and keeps it in hand for the next spot. On a saved decal it puts a copy in the middle of the view.
- **New · Decals · Duplicate.** Starts a second decal beside the first with the same settings, ready to drag into place. Works for pictures, sheets and nameplates.
- **Changed · Decals · Cleaner meshes.** No many-sided faces and no loose corners along edges. On a flat side a picture is two triangles, or follows its outline instead of steps.
- **Changed · Decals · Cleaner nameplates.** Raised letters share their corners with the plate, with few triangles and hardly any splinters. Save an older plate again to get this.
- **New · Model Splicer · Shorten a vehicle.** Choose a section along it. The section goes, its two ends are drawn together, and bogies, doors, lights and labels move along.
- **New · Model Splicer · See it closed up first.** On the Shorten tab, the 3D view can show the vehicle at its new length before anything is written.
- **New · Model Splicer · Delete a piece.** Takes what is in the box out of the model and leaves the clipboard as it is, for a coupler or a gangway.
- **New · Model Splicer · Only the one I clicked.** Click a part in the 3D view, and this button unticks the others the box reaches, so that the body behind a coupler stays whole.
- **New · Port a mod · Trams, buses and trucks.** They come along like trains, with their wheels, steering, brake lights and indicators. Private cars stay behind.
- **New · Port a mod · Planes and ships.** Rudders, ailerons, flaps, propellers, paddles and flashing lights get TPF3 animations. Check in the game that each turns the right way.
- **New · Port a mod · The installed game's sounds.** With the game folder set in Settings, choose from all of the game's vehicle sound sets for a mod whose own is missing.
- **Changed · Port a mod · Two fake bogies for each part.** TPF3 takes no more. For lorries with one for each axle, one in the middle of the rear axles stands for those.
- **New · 3D preview · Reflections and roughness.** The Reflections tick box shows each surface's gloss and metal, with a sky and landscape to reflect. Glass and decals reflect too.
- **New · 3D preview · Normal maps.** Rivets, panel lines and other relief from a material's normal map show up in the light, as strong as its normal_scale says.
- **New · 3D preview · Material scales.** albedo_scale and alpha_scale from the .mtl change the colour and opacity in the preview, as they do in the game.
- **Changed · Materials · Albedo scale with sliders.** Red, green and blue each have a slider and a number, and can go above 1. Before, it was a colour called Tint that stopped at 1.
- **Changed · Materials · The game's names and order.** Settings are listed as in the game's own Materials Editor, on a tab of their own beside the textures.
- **New · Materials · See changes as you make them.** The 3D view follows albedo, alpha, normal and emissive scale before you save.
- **New · Materials · Reset arrows.** Put back one value, a whole setting or a texture. A setting that is reset is taken out of the file, so the game uses its own values.
- **New · Materials · The game's templates.** Alpha test, dirt/rust and light receiver can be filled in with the values the game's own editor offers, such as Interior / Exterior Glass.
- **Fixed · Materials · Overlay textures.** New overlays were written under a made-up name, op1Tex. They now use the game's own, opTex1 and opTex2.
- **Fixed · Materials · Panel folds up after saving.** The settings you had open now stay open when you save.
- **Fixed · Labels · Letters-only labels.** The 3D preview showed a line's whole name where a label's filter keeps only part of it, such as the letters on a bus. Now it shows that part.
- **Changed · Labels · Demo line name N12.** It was 12, which leaves a letters-only label empty. If yours still says 12, change it at Line in the Labels row.
- **New · Discord · Show MCE on your profile.** Off until you switch it on in Settings › Discord. Shows what you are doing; file and mod names only if you tick them.

## 7.0.4 (2026-12-25)

- **New · Model Splicer · A wall behind a spliced cab.** The Wall tab closes the body where a piece was joined on, so the saloon no longer shows through the windscreen.
- **New · Model Splicer · The wall fits the body.** It takes the shape of the sides and roof where it stands. Drag it along the vehicle, and set its height and colour in the panel.

## 7.0.3 (2026-12-25)

- **Fixed · Model Splicer · Short, lowercase file names.** TPF3's mod upload tool complained about capitals and long names. Files the splicer made before keep their old names.
- **Fixed · Recess Cutter · Short, lowercase file names.** The meshes, material and textures of a new recess now follow the same naming as the Model Splicer. Older ones keep theirs.

## 7.0.2 (2026-12-25)

- **Changed · Tilt · Only the pantograph's head stays level.** Its base and arms lean with the roof, and the head stays on the wire. For a model that tilts already, save it again in Tilt.
- **Changed · Tilt · The arms reach for the wire.** They go up a few centimetres more as the body leans. A head too narrow for the lean slides along, so the wire stays on it.
- **Changed · Pantographs · Folds onto a leaning roof.** A pantograph that goes down on a tilting train comes to lie on the roof. One set up on such a train gets a level head too.

## 7.0.1 (2026-12-25)

- **New · Decals · Decal sheets.** Use a decal sheet opens one image with many logos or numbers on it. Click one to put it on the model, or drag a box round any part.
- **New · Decals · Change what a decal shows.** Pick, beside Shows, opens a decal's image so you can choose another part of it. The decal keeps its place and scale.
- **New · Decals · Several decals from one sheet.** The sheet stays open after a save. The next decal from it starts at the same scale as the last, so numbers match in size.
- **Fixed · Port a mod · The game finds ported mods.** mod.json is written with every field and the spelling of the game's own mods. Mods made by a livery or an FBX import get the same file.
- **Fixed · Port a mod · Textures get all their smaller sizes.** An old .dds with only its full size gets the rest, as the game reports an error without them. Import FBX does the same.
- **New · Validate · Fix button.** Corrects the severities in mod.json, or adds the smaller sizes textures lack, in mods ported before. The old files are backed up.

## 0.7.0 (2026-12-25)

- **Changed · Updates · One version number for both apps.** The editor and Malen now have the same version number, and each new version comes out for both.

## 0.5.52 (2026-12-25)

- **New · Model Splicer · Cut or copy a piece of a model.** Put a box round it in the 3D view. Surfaces are cut at the box, in every LOD. In the Tools menu, or Ctrl+Shift+X.
- **New · Model Splicer · A clipboard for pieces.** They stay after you open another model or restart the app, until you delete them.
- **New · Model Splicer · Paste into this or another model.** Move, turn and scale the piece in the 3D view before it is saved. Other end puts it on the other end of the vehicle.
- **New · Model Splicer · Cut out what is in its place.** A tick box while placing: the 3D view shows the model with the hole. The model can keep its own bogies and wheels.

## 0.5.51 (2026-12-25)

- **New · Decals · Nameplates with depth.** Make a nameplate turns text into a solid plate with raised letters and a rim. Choose the font, outline, colours, depth, metal and shine.
- **New · Decals · Plaques and badges from an image.** Raised plate gives an image a thickness along its outline, and its light or dark parts stand out from the face.
- **New · Decals · Plates fit the bodyside.** A plate stays flat with edges that reach back to the side, or bends evenly with it.
- **Changed · Decals · Save stays in view.** Save to the model and Cancel are at the foot of the panel, however long the settings get.

## 0.5.49 (2026-12-24)

- **Changed · Tilt · Pantographs stay on the wire.** The pantograph keeps upright and the roof moves under it, as on a Pendolino. For a model that tilts already, open Tilt and save the changes.
- **New · Tilt · The overhead wire in the 3D view.** Drawn in yellow, so you can see where the head runs as the body leans. Lean with the body puts the pantograph back on the roof.
- **Changed · Pantographs · Works on a train that tilts.** A pantograph set up on a tilting model is placed clear of the leaning body, so it stays upright on the wire.

## 0.5.48 (2026-12-24)

- **Changed · Pantographs · A shorter panel.** What it does in game, whether it touches the wire, and Try it at the bottom. The numbers are out of the way under Other heights.
- **New · Pantographs · Correct the arms by clicking.** Shows the pantograph from the side in colours. Click the pin a joint turns on, or put a loose piece on another arm.
- **New · Pantographs · Change one that's saved.** Open the panel again to play a pantograph you set up before, or to correct it.
- **Fixed · Pantographs · Arms that stay together.** Joints are found from the arms, loose pieces are no longer torn in two, thin rods keep to their ends, and the arms fold flat.
- **Fixed · Pantographs · At the wire when nothing moves it.** A saved pantograph stood as it was modelled, often too high. It now stands at the wire. Save older ones again.

## 0.5.47 (2026-12-24)

- **Fixed · 3D preview · Models that never finished loading.** If a game archive had one file that can't be unpacked, the archive was unpacked again for every part of a model borrowed from it.
- **Fixed · 3D preview · Reloading over and over.** Unpacking an archive again changed its files, so the preview reloaded the model each time. Unpacked files are now left alone.
- **Changed · 3D preview · Archives unpack faster.** Files in the game's archives are unpacked several at a time, and one archive no longer waits for another.
- **Fixed · Materials · Lag with a model open.** The list of materials looked up every file each time the window was drawn. It now does so only when you right-click a material.
- **Changed · Validate · Checking a mod is faster.** A file that many models use is looked up once per check, and a long list of problems no longer slows the window down.

## 0.5.46 (2026-12-24)

- **New · Port a mod · Turn TPF1 and TPF2 trains into a TPF3 mod.** File › Port a mod reads a folder or ZIP and writes the vehicles you tick, with their train sets, into your staging area.
- **New · Port a mod · Leaves out what isn't needed.** Unused files, extra copies of identical files and copies of the game's dirt textures stay behind. The old mod isn't changed.
- **New · Port a mod · A list of what's left to do.** Names each missing part, texture or sound and opens the tool for it.

## 0.5.45 (2026-12-24)

- **New · Import FBX · Turn an .fbx into a new model.** File › Import FBX makes the meshes, LODs, materials, textures, animations, lights and seats from a file exported by Blender.
- **New · Import FBX · Add an .fbx to the open model.** Attach its parts to any part of the model, or give parts of the same name a new shape. Both are shown in the 3D view first.
- **New · Import FBX · Import again after a change.** Importing over a model replaces its shape and keeps its details, lights and materials.

## 0.5.44 (2026-12-24)

- **New · Asset menus · Put vehicles and other models in the asset menus.** Make and change the entries of tabs such as Landscaping › Vehicles, with a button for each livery.
- **New · Asset menus · Variants with other lights.** Lights… adds a copy of a vehicle with only its tail lights lit, or its head and bodyside indicator lights (BIL).
- **New · Asset menus · Tabs and filters of your own.** New tab… makes a tab or a filter for the asset menus.
- **New · Tilt · Make a train lean into curves.** Tools › Tilt puts the parts you tick on a leaning node, played by the game's tilting script. Set the angle and height, and try it in the 3D view.
- **New · Pantographs · Pantographs that rise and lower.** Makes a stiff pantograph rise to the overhead wire and fold where there is none, or sets it to the wire's height for good.
- **New · Add or remove parts · Headlights and taillights.** The Add parts tab shows a light cluster head on and finds its lenses. Drag headlights, marker lights and taillights into place, and they go onto the model with it.
- **Changed · Add or remove parts · Overhead wire in the Pantograph tab.** Shows the game's wire at its height above the rails, then opens Pantographs on the one you added, to fit it.
- **Fixed · Add or remove parts · Lights copied to the other end.** A headlight copied with Other end too was lit at the tail of the train. It now lights up when that end leads, and a taillight when that end is last.

## 0.5.43 (2026-12-24)

- **New · Changes by tool · A list of every change.** Help › Changes by tool lists the changes made to each tool, by version. The box at the top searches them.
- **New · Menus · Marks on new tools.** A tool that is new or has changed since your last version carries a mark until you use it. Point at it in a menu to see what changed.
- **Changed · Updates · Notes before you update.** What's new in the update bar lists what changed in every version between yours and the new one.

## 0.5.42 (2026-12-24)

- **New · Labels · Label numbers in the 3D preview.** Numbers in the Labels row outlines every label and shows its place in the list. Clicking a number opens that label's values.

## 0.5.41 (2026-12-24)

- **New · Report a bug · Report a bug window.** Fills in an issue on the editor's GitHub page with system details and the newest crash log. You see all of it first, and post it yourself.
- **Fixed · Copy and paste · Copy and paste with other programs.** Text copied in the editor can be pasted in other programs, and the other way round. It only worked inside the editor.

## 0.5.40 (2026-12-24)

- **New · Staging areas · Compare both staging areas.** Lists the mods in your staging area and the game's, shows which copy is newer, and copies files either way. Files it replaces are backed up.

## 0.5.39 (2026-12-24)

- **New · Materials · Materials panel.** Change a material's type, textures and settings, or make a new material and put it on the parts you tick.

## 0.5.38 (2026-12-24)

- **New · Sound sets · Sound sets window.** Edit, copy or make the sound sets that vehicles use.

## 0.5.37 (2026-12-24)

- **Changed · Updates · TPF3 in every name.** The editor is now called TPF3 Model Editor. Its settings and backups folders are renamed the first time it starts.

## 0.5.36 (2026-12-23)

- **Changed · Livery Wizard · Points to the Icon Maker.** The wizard now says to make the vehicle's icons with the Icon Maker.

## 0.5.35 (2026-12-23)

- **Changed · Menus · Icons, groups and short names.** Every tool has an icon and a shorter name, and the Tools menu is grouped by what the tools are for.
- **New · Menus · A panel that explains each command.** Pointing at a command in a menu shows what it does and its shortcut.

## 0.5.33 (2026-12-23)

- **Fixed · Pantographs · Pantographs that swap by direction.** Some vehicles swap a raised and a lowered pantograph by direction. Show it: Always up takes only the raised one.

## 0.5.29 (2026-12-23)

- **Fixed · Recess Cutter · Checker pattern in the game.** New recesses use a colour texture the game shows. Repair its texture mends the ones already cut.

## 0.5.27 (2026-12-23)

- **New · Model details · Edit every value of a model.** Edit a model's name, years, price, power, capacity, particles and every other value in its .mdl file.

## 0.5.26 (2026-12-23)

- **New · Pantographs · Add a pantograph from another vehicle.** The Pantograph tab lists the vehicles that have one. Click one to see it on your roof, then set its place and height.

## 0.5.24 (2026-12-23)

- **Fixed · Validate · Game textures reported as missing.** The game's own textures are no longer errors. What can't be checked gives one note with the reason.

## 0.5.22 (2026-12-23)

- **New · Add or remove parts · Parts panel.** Click parts in the 3D view to take them off, or add headlights, shoe gear and other parts from any other model.

## 0.5.20 (2026-12-23)

- **New · Decals · Put an image on the model.** Place an image on the bodyside, scale and turn it, and save it as a mesh of its own that follows the surface.

## 0.5.17 (2026-12-23)

- **New · First start · Setup and tour.** The first start looks for your folders or lets you choose them. The Help menu has the setup and a tour of the window.

## 0.5.16 (2026-12-23)

- **Changed · Buttons and lists · New animations.** Related buttons join into one strip and lists roll down. Each animation has a switch in Settings › Embellishments.
- **New · 3D preview · Name plate.** Shows the open model's file name, its mesh and material counts, and the last Validate result.

## 0.5.13 (2026-12-23)

- **New · Recess Cutter · Cut a recess into a roof.** Place a box-shaped recess on the roof in the 3D view. The walls and floor get a texture of their own or the roof's.

## 0.5.10 (2026-12-22)

- **New · Windows · Windows version.** The editor is also a single .exe for Windows, which updates itself.

## 0.5.9 (2026-12-22)

- **Changed · Icon Maker · Icons like the official editor's.** Icons show the same side as the official editor's, on a strip of track, and are lit more brightly.

## 0.5.8 (2026-12-22)

- **New · Mod details · Edit a mod's name and description.** Edits the mod's name, description and creators. Only the fields you change are written, with a backup.
- **Fixed · Menus · Ctrl+Shift shortcuts.** A shortcut with Ctrl+Shift no longer runs the command that has the same key with Ctrl alone.

## 0.5.7 (2026-12-22)

- **Changed · Copy and rename · Use a file that already exists.** If the new name is taken, Use existing points the same paths at that file and overwrites nothing.

## 0.5.6 (2026-12-17)

- **Changed · Validate · Checks from the official TPF3 docs.** Adds checks for bogies, seats, cargo, slots, labels, lights, animations and mod.json.
- **New · Model details · Edit model window.** Edit LOD distances, the bounding box, where nodes stand, material order and Vehicle Store groups.
- **Changed · 3D preview · More markers and overlays.** Shows axles, wheels, bogies, cargo bays and slots, a figure for scale, dirt and rust, and the time of day.

## 0.5.5 (2026-12-17)

- **New · Icon Maker · Make icons from the 3D preview.** Makes the store picture, the small icon and the list icon of the open vehicle, in the game's sizes.

## 0.5.4 (2026-12-17)

- **New · Multiple units · View and edit multiple units.** Open a .mu.lua to see the whole train. Turn, move, add and remove its cars, and edit its store fields.

## 0.5.2 (2026-12-17)

- **New · Copy and rename · Copy or rename models and materials.** Copies or renames a file and corrects every path to it in the mod. You see the changes first, and can undo them.

## 0.5.1 (2026-12-17)

- **Changed · Mods list · Grouped by where mods are.** Mods are listed under Staging area, Mods folders, Mod Hub, and Game & DLC. The staging area has its own setting.

## 0.5.0 (2026-12-16)

- **New · Updates · The editor updates itself.** Looks for a new version at the start, downloads it and offers to restart. Help › Check for updates turns this off.

## 0.4.9 (2026-12-15)

- **New · Texture browser · Swap a material's textures.** Clicking a texture opens a file browser in the folder it is in. The file you pick is written into the material.

## 0.4.8 (2026-12-15)

- **Changed · Livery Wizard · Saves into the staging area.** The wizard suggests the staging area instead of the game's own folder, where writing is refused.

## 0.4.7 (2026-12-15)

- **Changed · Models list · Folders and a better filter.** Models are listed in a tree of folders. The filter finds words in any order, and Ctrl+F jumps to it.

## 0.4.6 (2026-12-15)

- **Fixed · 3D preview · Stripes in the ground shadow.** The shadow on the ground is now even.

## 0.4.5 (2026-12-15)

- **Changed · Labels · Labels drawn on the model.** Labels are drawn on their own rectangle on the model, with the game's rules for size, alignment and fitting.

## 0.4.4 (2026-12-15)

- **Fixed · 3D preview · Textures of converted TPF2 mods.** Materials converted from TPF2 show their textures instead of grey.

## 0.4.3 (2026-12-15)

- **Changed · 3D preview · Models open faster.** Textures load side by side and stay compressed, and Validate runs in the background.

## 0.4.2 (2026-12-14)

- **Changed · Mods list · Mods listed by name.** Mods show their name instead of the folder's. A mod from the Mod Hub has Copy to edit, which copies it to your staging area.

## 0.4.1 (2026-12-14)

- **New · Labels · Labels in the 3D preview.** Shows a model's labels, with sample text you can edit.
- **New · 3D preview · Sun and light projection.** Ctrl and drag moves the sun. A vehicle's lights shine on the model and the ground.

## 0.4.0 (2026-12-14)

- **New · App menu · Icon and app menu entry.** The editor has its own icon and can add itself to the desktop's app menu.

## 0.3.9 (2026-12-14)

- **New · Dependencies · Find the mods a mod needs.** Lists the other mods that a mod needs, where each one is, and which are missing.
- **New · Export mod · Export without other mods' files.** Saves a copy of the mod that leaves out files it shares with the mods it depends on.

## 0.3.8 (2026-12-14)

- **Changed · Mods list · Go from mods to models.** The left panel goes from your mods to a mod's models to the open model, with a back button.

## 0.3.6 (2026-12-14)

- **Changed · Buttons and lists · New look.** Dark blue colours, new fonts and animated buttons.

## 0.3.5 (2026-12-14)

- **New · 3D preview · View modes.** Adds wireframe, normals, metal, gloss and other views, and overlays for nodes, boxes, seats and lights.

## 0.3.3 (2026-12-14)

- **New · 3D preview · Lights.** Lights glow in their own colour, each kind has a switch, and Night darkens the rest.

## 0.3.2 (2026-12-14)

- **New · Mod Hub · Open mods from the Mod Hub.** Lists the mods you subscribed to on mod.io. Open or repaint one, or copy it into your own folder.

## 0.3.1 (2026-12-14)

- **New · 3D preview · Play animations.** Pick one of the model's animations to play, pause or step through.
- **Fixed · 3D preview · See-through bodies.** Bodies with their windows in the same texture now look solid.

## 0.3.0 (2026-12-14)

- **New · 3D preview · 3D preview.** Shows the open model put together with its textures, and updates when a file is saved.
- **Changed · 3D preview · Reads the game's packed files.** Vehicles in the game's .zip archives and DLC can be opened too.

## 0.2.0 (2026-11-26)

- **New · Livery Wizard · Livery Wizard.** Repaints a vehicle step by step as a new mod, and shows every file before it writes them.
- **New · Validate · Check a mod.** Lists every problem found in a mod's files in one go.
