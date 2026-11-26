# TF3 model editor

A personal model editor for Transport Fever 3 reskins, built for Linux (Bazzite, Wayland).
The goal is to turn "I want this vehicle in a new livery" into a few clicks, with every
file TF3 needs written correctly the first time. TF3's official Model Editor stays
installed alongside; nothing here replaces or touches it.

Plan: [TF3 Model Editor Plan](https://claude.ai/artifact/KLZHrTU6k2wgjJ2G8MF2Tv)

## Status

**Phase 1 of 6: read, write and validate TF3 files.** No window yet; this is the
foundation the Livery Wizard (phase 2) is built on, plus a small command-line tool.

| Phase | What | State |
|---|---|---|
| 1 | Read/write `.mdl`, `.mtl`, `mod.json`; validator that lists every problem | done |
| 2 | Livery Wizard, path picker, safe save with diff + confirm, TF2-style window | next |
| 3 | 3D preview (LOD strip, age/colour, live texture reload) | |
| 4 | Automatic icons (`_store`, `_small_icon`, `_icon20`) | |
| 5 | TF2 comforts (overlays, reference model, templates, batch edits) | |
| 6 | Optional: FBX import, animations | |

## Try it

```sh
cd model-editor
cargo build --release

# Check a mod. Point at the game and your mods folder so references into them are checked too.
./target/release/tf3me validate ~/path/to/my_mod \
    --game ~/.steam/steam/steamapps/common/"Transport Fever 3" \
    --mods ~/path/to/mods

# See what's inside a model or material, in plain words.
./target/release/tf3me inspect ~/path/to/my_mod/content/vehicle/bus/bus.mdl
```

`--game` and `--mods` can also come from `TF3_GAME_DIR` and `TF3_MODS_DIR`
(colon-separated). Exit code is 1 when there are errors, so it works in scripts.

Example output:

```text
error   content/vehicle/bus/bus.mdl  uses files from mod 'someone_bus', but mod.json doesn't list it as a dependency
        → add it to "dependencies" in mod.json so the game loads it first
warning content/vehicle/bus/mat/body_red.mtl:2  texture (Base colour + opacity) "tex/body_red_alb.dds" isn't there, but body_red_alb.tga is
note    1 reference not checked: the game folder isn't set, so base-game files can't be checked
```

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
  crates/tf3-formats/   library: Lua data files, paths, mod.json, validator, safe saving
  crates/crashlog/      verbose crash logs
  crates/tf3me/         command-line tool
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
`someone_bus::/vehicle/bus/mat/body.mtl` in your repaint. This is what the Livery
Wizard will use.

### Saving

`write::WritePlan` shows what will change (new, modified, unchanged) before writing,
refuses to overwrite unless allowed, backs up anything it replaces, writes each file
atomically (temp file + rename), and refuses to write inside protected folders such as
the game install.

### Crash logs

On a crash, a log goes to `~/.local/state/tf3-model-editor/crashes/` with the full
backtrace, the last 200 actions, the open files, and system details (OS, kernel,
Wayland/X11, Flatpak, GPU and driver). Run `tf3me crash-test` to see one.

## Not done yet

- `.msh`/`.msh.blob` binary contents are not read or written; repaints don't change
  meshes, so phase 1 only checks they exist.
- Icon sizes and folders aren't documented in the pages read so far; phase 4 will pin
  them down from the official editor's output.
- Flatpak packaging comes with the first window (phase 2).
