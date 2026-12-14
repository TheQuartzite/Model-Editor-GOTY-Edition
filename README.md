# TPF3 bits and bobs

Personal tools for reskinning Transport Fever 3 on Linux.

| Folder | What |
|---|---|
| `model-editor/` | TF3 model editor: Livery Wizard, validator, TF2-style layout |
| `malen/` | Malen.org: Paint.NET-style art app for Linux, tuned for TF3 textures |

Each app lives in its own folder with its own README.

`shared/` holds small crates both apps use (currently the update checker).

## Updates

Pushing a tag such as `model-editor-v0.3.5` or `malen-v0.1.1` builds that
app's AppImage and publishes it as a GitHub release (bump the version in the
app's `Cargo.toml` first; the build checks they match). Each AppImage carries
update information, so after you add it to Gear Lever once, Gear Lever shows
an Update button whenever a newer release is out. Both apps also check at
launch and show a small banner, and have Help → Check for updates.

Releases must be publicly readable for this to work: Gear Lever and the apps
don't sign in to GitHub.
