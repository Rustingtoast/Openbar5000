---
title: Working on Openbar5000
tag: dev
---

# Working on Openbar5000

> For developers. How the code is laid out, how the parts talk to each other, and how to build, test and change it. To add to the player without changing its code, write a [plugin](plugins.md) or a [skin](skins.md) instead.

## Build and run

You need Rust (through [rustup](https://rustup.rs): the version in `rust-toolchain.toml` is installed by itself) and, on Linux, the sound and windowing headers:

```
sudo apt-get install -y build-essential pkg-config libasound2-dev \
    libxkbcommon-dev libxcb1-dev libx11-dev libxcursor-dev \
    libxrandr-dev libxi-dev libgl1-mesa-dev libfontconfig1-dev
```

On macOS, the Xcode command line tools (`xcode-select --install`); on Windows, the MSVC build tools.

```
cargo run -p app          # the app, with your own settings and music
cargo run --bin demo      # the demo: a made-up library, nothing of yours touched
cargo test --workspace    # every test
cargo doc --open          # the code's own documentation, in your browser
```

The demo is the quickest way to see a change: three albums with covers and synced lyrics, two years of listening for the statistics, and the example plugins. See "The demo" in [Testing and the MCP server](testing.md).

## The code

```
crates/
  engine/        playback, with no UI: decode -> effects -> output,
                 the playlist and queue, tags, waveform and spectrum
  ui/            the windows, in Slint (ui/*.slint)
  app/           the app: the engine wired to the windows, settings,
                 the database, plugins, skins, statistics, ...
  plugin-api/    what native plugins implement, and the C ABI they use
  plugin-host/   loading native plugins
  mcp/           the MCP server, for testing with an AI agent
plugins/
  examples/      the example plugins (Lua, themes, a skin), tested by CI
  gain-dsp/      an example native audio effect, in Rust
patches/         Slint crates with fixes not released upstream yet
compile/         the release build scripts and installers
docs/            this guide, also built into the app (Help > Documentation)
```

Every module starts with a comment saying what it's for: `cargo doc --document-private-items --open` is a good map.

## How the parts talk

```
   UI thread                          engine thread
 +------------------+   EngineCommand  +--------------------+
 |  app (wiring)    | ---------------> |  PlaybackEngine    |
 |  Slint windows   |                  |  playlist, queue   |
 |  poll timer      | <--------------- |  decode -> DSP ->  |
 +------------------+   EngineEvent    |  output            |
          |                            +--------------------+
          +------ PlaybackClock (shared, lock-free) ------+
```

- **The engine runs on its own thread.** The app sends it `EngineCommand`s (load, play, seek, queue a song, ...) and never waits for an answer. The engine sends `EngineEvent`s back (the song changed, the playlist changed, a spectrum frame, an error).
- **The poll timer** in `app::wiring` runs on the UI thread. It takes the engine's events, and sets the position, the lyric line and the visualizations in the window. It slows down when the window can't be seen and when the computer is struggling (`load_guard`), so an idle player costs next to nothing.
- **The `PlaybackClock`** says where in the song what's heard is, from any thread, without asking the engine. The seek bar, the lyrics and the turning record read it.
- **The windows** are Slint components (`crates/ui/ui`). They hold no logic beyond layout: every callback goes to `app::wiring`, which does the work. A window's state lives in its properties, set by the app.
- **Settings** (`app::settings`) are fields of one `Settings` struct, saved as key/value rows in the SQLite database (`app::store`). Playlists, themes and the listening history live there too, with numbered migrations for schema changes.

## Plugins, in the code

There are three kinds, each with its own module:

- **Lua scripts, themes, panels and layouts**: `app::mods`. Scripts run in a sandbox (`mods::script`, with mlua): limited time and memory per call, no files or programs. `mods::app` connects them to the player.
- **Skins**: `app::skins`. A skin's `.slint` file is compiled at run time (slint-interpreter) against the skin API in `crates/app/skin-api/openbar.slint`. A bridge keeps the skin's properties in step with the classic window, which stays hidden behind it.
- **Native audio effects**: `plugin-api` and `plugin-host`. A library exports one C function that returns its vtables; the host wraps them as the same `Dsp` trait the built-in equalizer implements.

Every example in `plugins/examples` is loaded and played through by the tests.

## Making a change

Some common changes, and where they go:

- **A preference**: a field in `app::settings::Settings`, read in `Settings::load` and written in `Settings::save` (no migration needed), and its control in `crates/ui/ui/settings_window.slint`, connected in `app::wiring`.
- **A panel**: a `PanelKind` in `app::layout`, its Slint component, and its place in the panel menus. Panels that cost something to draw stop when hidden.
- **Something the engine does**: an `EngineCommand` variant, handled in `engine::playback_engine`, and an `EngineEvent` if the app needs to hear back.
- **A remote control command** (for testing and the MCP server): `app::control::handle`.
- **A page of this guide**: a Markdown file in `docs/`, added to `SOURCES` in `app::docs` (a test checks you did), and to `docs/index.md`.
- **A fix in Slint**: in `patches/`, written up in `patches/README.md` (what, why, and what it changed), until it's released upstream.

## Rules the code keeps

- **Fix it properly.** No quick workaround that will break later; if Slint or a library is wrong, patch it in `patches/` and say why.
- **Every platform.** Windows, macOS and Linux (X11, Wayland and Flatpak) all ship. A change for one is checked on the others (CI tests all three).
- **Light on old machines.** The player has to run smoothly on an 8th-generation Intel i5. Nothing runs while it isn't needed: hidden panels don't draw, the poll slows while the window can't be seen, and the visualizations follow the [performance settings](performance.md).
- **Tests.** A fix comes with a test that would have caught it. The app-level tests (`crates/app/src/app_tests`) drive the real windows through their callbacks, with the app's own settings and database in a temporary folder.
- **Docs.** Every module and public item has a doc comment (the engine and plugin crates fail CI without one), and `cargo doc` builds with no warning. User-visible changes go in this guide, with a picture.
- **clippy** has nothing to say: `cargo clippy --workspace --all-targets -- -D warnings`.

## Releasing

`compile/README.md` explains the build scripts and the release workflow, which builds the Windows MSI, the macOS disk image and the Linux Flatpaks on GitHub's machines and publishes them. Each release has its own "What's New" (`app::release_notes`), shown once after updating.
