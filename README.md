# Model Editor GOTY Edition

Home-made tools for reskinning Transport Fever 3 on Linux (built and used on
Bazzite, Wayland) and Windows. Both apps are written in Rust and share one look.

| App | What it does |
|---|---|
| [TPF3 Model Editor](model-editor/) | Repaint vehicles with the Livery Wizard, preview whole models in 3D, open Mod Hub mods, check mods for problems, and export them without their dependencies' files. |
| [Malen.org](malen/) | A Paint.NET-style image editor tuned for TPF3 textures: DDS and TGA in and out, layers, visible alpha, and a view of the texture on its 3D model. |

![TPF3 Model Editor](model-editor/docs/screenshots/3d-preview.png)

## Download

Get both apps from the [Releases page](https://github.com/TheQuartzite/Model-Editor-GOTY-Edition/releases).
After that they update themselves.

- **Linux:** the `.AppImage`. Make it executable (`chmod +x`), or open it with
  Gear Lever.
- **Windows 10 and 11:** the `.exe`. There's nothing to install: keep it in a
  folder of your own, such as `Documents\TPF3 tools` (not Program Files, or it
  can't update itself). The first time, Windows may say it "protected your PC"
  because the file isn't signed: choose **More info**, then **Run anyway**.

Each app's folder has its own README with install steps and details. These are
personal tools, shared as they are; TPF3's official Model Editor is still needed
alongside them.

Transport Fever 3 is a game by Urban Games. This project is not affiliated with
or endorsed by them.

## Licence

[MIT](LICENSE). The bundled fonts (Lato, IBM Plex) are under the SIL Open Font
Licence; see the `OFL.txt` files next to them.
