# Example plugins

Each folder here is a working plugin. To try one, copy its folder into your
plugins folder (Preferences › Plugins › Open Plugins Folder), then press
Reload Plugins.

| Plugin | Shows |
|---|---|
| `now-playing-toast` | events, reading the track, messages |
| `skip-intros` | menu items, per-track settings kept in storage, seeking |
| `listening-streak` | storage across runs, the `second` event |
| `neon-themes` | a theme pack: no script at all |
| `session-panel` | a panel of its own, with a button, and a layout that places it |
| `random-queue` | changing the queue with the `playlist` permission |
| `shelf-skin` | a skin: a whole window of its own in place of the classic one |

Two native examples live beside this folder, as Rust crates to build:
`plugins/gain-dsp` (an audio effect) and `plugins/tone-decoder` (a new file
type).

The guide to writing plugins is in the app under Help › Documentation ›
Writing plugins, and in `docs/plugins.md`.
