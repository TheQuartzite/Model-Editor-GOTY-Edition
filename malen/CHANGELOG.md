# What changed in Malen.org

The app shows these notes in Help › Changes by Tool, beside the tools, and before an update.
Each release's page on GitHub is filled in from here too.

A line is `- **Kind · Tool · Title.** Text`. The kind is New, Changed or Fixed. The tool is
the name the app lists it under. Say precisely what the change does, in at most 170
characters. The version at the top must be the app's own: a test checks it.

## 7.1.7 (2027-01-02)

- **New · Touch screen · Steam Deck and touch screens.** Two fingers move and zoom a view. Buttons and handles grow once you touch the screen, or from the start on a Deck.
- **New · Touch screen · Touch bar.** Has buttons for moving and zooming with one finger, as Steam's Gaming Mode passes on only one. Settings › Touch turns it on or off.

## 7.1.6 (2026-12-28)

- **Changed · Updates · Same version as MCE.** Nothing else in Malen changed. The new Modular Creation Engine can start an empty mod, and Validate finds why wheels and doors stand still.

## 7.1.5 (2026-12-27)

- **Changed · Updates · Same version as MCE.** Nothing else in Malen changed. The new Modular Creation Engine shows draw calls and notes what Mod.io and the consoles may object to.

## 7.1.4 (2026-12-27)

- **Changed · Updates · Same version as MCE.** Nothing else in Malen changed. The new Modular Creation Engine fixes the rim round decals, and pantographs on tilting trains.

## 7.1.2 (2026-12-26)

- **Changed · Updates · Same version as MCE.** Nothing else in Malen changed. The new version of Modular Creation Engine uses less memory after opening models.

## 7.1.1 (2026-12-26)

- **Changed · Updates · Same version as MCE.** Nothing else in Malen changed. What is new in Modular Creation Engine is listed in its own Help menu.

## 7.1.0 (2026-12-25)

- **Changed · Updates · The model editor has a new name.** TPF3 Model Editor is now called Modular Creation Engine, or MCE for short. Malen lists the same mods and folders as before.
- **New · Discord · Show Malen on your profile.** Off until you switch it on in File › Settings. Shows what you are doing; file and mod names only if you tick them.

## 7.0.4 (2026-12-25)

- **Changed · Updates · Same version as the editor.** Nothing else in Malen changed. The new version of the TPF3 Model Editor can put a wall behind a spliced cab.

## 7.0.3 (2026-12-25)

- **Changed · Updates · Same version as the editor.** Nothing else in Malen changed. The new version of the TPF3 Model Editor gives spliced files shorter names.

## 7.0.2 (2026-12-25)

- **Changed · Updates · Same version as the editor.** Nothing else in Malen changed. The new version of the TPF3 Model Editor changes how pantographs tilt.

## 7.0.1 (2026-12-25)

- **Fixed · Save · Mipmaps stay on.** Unticking Generate mipmaps now counts for that image only, not for the ones after it. TPF3 reports an error for a texture without them.

## 0.7.0 (2026-12-25)

- **Changed · Updates · One version number for both apps.** Malen and the TPF3 Model Editor now have the same version number, and each new version comes out for both.

## 0.6.13 (2026-12-24)

- **Changed · Window · The graphics card puts layers together.** Only changed pixels are sent to it. Changing a layer's opacity, blend mode, order or visibility sends none.
- **Changed · Wrapped View · Follows the canvas with less work.** The model takes its picture from the layers already on the graphics card.
- **Changed · Window · Without a graphics card.** The processor puts layers together as before, also for images with more than 1 GB of layers or when graphics memory runs out.

## 0.6.12 (2026-12-24)

- **Changed · Window · Less waiting after each change on big images.** Only the layer you changed gets a new thumbnail, and the layers aren't put together a second time for the tab's.
- **Changed · Window · Big images are drawn faster.** Getting a changed image ready for the screen uses all processor cores, and layers are only blended where the upper ones have something.
- **Changed · Gradient · Dragging a gradient on a big image.** It uses all processor cores, and is drawn once per frame instead of once per mouse movement.
- **Changed · Window · Large and detailed selections.** The outline is worked out once, not in every frame, and moving a selection only goes through the part that is selected.

## 0.6.11 (2026-12-24)

- **New · Window · See where Save writes.** The status bar names the mod and file that Ctrl+S writes, or says that the open texture is read only.
- **Changed · Save · Mod Hub textures.** Saving a texture opened from the Mod Hub opens the folder of the same file in your staging area, if it is there.
- **Fixed · Save · Folders that were moved.** If a texture's folder was moved or deleted while it was open, Save makes the folder again and tells you.
- **Fixed · Save · Files another program has open.** Save tries again for half a second. If it still can't replace the file, the old one stays and Malen says so.
- **Fixed · Save · One file in two tabs.** A file whose path is written another way no longer opens twice, and Save As refuses a file that is open in another tab.

## 0.6.10 (2026-12-24)

- **New · Changes by tool · A list of every change.** Help › Changes by Tool lists the changes made to each tool, by version. The box at the top searches them.
- **Changed · Updates · Notes before you update.** What's new in the update bar lists what changed in every version between yours and the new one.
- **New · Window · Marks on new tools.** A tool that is new or has changed since your last version carries a mark until you use it. Point at it to see what changed.

## 0.6.9 (2026-12-24)

- **New · Move Selected Pixels · Resize and rotate.** Drag the handles to resize pasted or selected pixels, or the dot to rotate them. Width and Height set an exact size.
- **New · Move Selected Pixels · Centre buttons.** Centre in the tool's options puts pasted or selected pixels in the middle of the image. The Layers panel has one for a whole layer.

## 0.6.8 (2026-12-24)

- **Fixed · Wrapped View · Scrambled see-through bodies.** Train bodies with their windows in the same texture no longer show their far side in slivers.

## 0.6.7 (2026-12-24)

- **New · Report a bug · Report a Bug window.** Fills in an issue on Malen's GitHub page with system details and the newest crash log. You see all of it first, and post it yourself.
- **New · Copy and paste · Images to and from other programs.** Copy and paste images between Malen and other programs. Colour under transparent pixels is kept.

## 0.6.6 (2026-12-24)

- **Changed · Window · TPF3 in every name.** TF3 is now written TPF3 in the app.

## 0.6.5 (2026-12-23)

- **New · First start · Setup and tour.** The first start asks about the Mods list and the app menu. The Help menu has the setup and a tour of the window.

## 0.6.4 (2026-12-22)

- **New · Windows · Windows version.** Malen is also a single .exe for Windows, which updates itself.

## 0.6.3 (2026-12-22)

- **New · Wrapped View · Show and hide parts.** Each material of the model has a box to show or hide it, and Only this image hides all the others.

## 0.6.1 (2026-12-22)

- **Fixed · Copy and paste · Ctrl+C, Ctrl+X and Ctrl+V.** The three shortcuts work on the image again.

## 0.6.0 (2026-12-22)

- **New · Text · Text tool.** Puts text on the image in any installed font. It can be edited until you place it.

## 0.5.1 (2026-12-17)

- **New · Mods list · Switch between mods and textures.** Lists your mods in the same groups as the model editor. Click a mod for its textures, and a texture to open it.

## 0.5.0 (2026-12-16)

- **New · Updates · Malen updates itself.** Looks for a new version at the start, downloads it and offers to restart. Help › Check for Updates turns this off.

## 0.4.0 (2026-12-15)

- **New · Shapes · Shapes tool.** Draws 11 shapes, as an outline, filled or both. Move, resize, rotate and restyle a shape before you place it.
- **Fixed · Colors · Hex codes.** A hex code can be typed for the primary and the secondary colour.

## 0.3.0 (2026-12-14)

- **New · Wrapped View · The texture on its model.** Shows the open image on its 3D model beside the canvas, and updates while you paint.

## 0.2.0 (2026-12-14)

- **Changed · Window · New look, icon and app menu entry.** Malen has the model editor's look and its own icon, and can add itself to the desktop's app menu.

## 0.1.0 (2026-11-26)

- **New · Window · First version.** Opens and saves DDS, TGA, PNG, JPG and BMP. Has layers, selections, brushes, adjustments, channel editing and undo.
