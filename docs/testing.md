---
title: Testing and the MCP server
tag: dev
---

# Testing and the MCP server

> For developers. How Openbar5000 is tested, and how an AI agent can launch, drive and look at the app through its MCP server.

## The tests

- `cargo test --workspace` runs every test: the engine, the plugin host, the app's logic, the plugin system and the example plugins.
- `cargo clippy --workspace --tests` must have nothing to say.
- `cargo test -p app review_screenshots -- --ignored` draws the year in review from made-up listening into `screenshots/` (which git ignores).

Every example plugin in `plugins/examples` is loaded and played through by the tests, so a change that breaks a plugin breaks the build.

## The demo

```
cargo run --bin demo
```

The demo is Openbar5000 on a made-up library, for showing it off and trying things out without your own music:

- **Three albums** of generated songs, with covers and synced lyrics, already in the playlist, two more playlists and the media library.
- **Two years of listening**, with tastes that change: one artist found in 2025, another in 2026, two older albums fading out. Statistics, and every year in review, have something to show. In December and January, the year in review is offered as the demo opens.
- **The example plugins** from `plugins/examples`, Shelf (the skin) among them.
- **Pretend it's**, in Preferences › Appearance › Logo: each holiday's logo, or an ordinary day's, until the app closes. (Debug builds of the app itself have it too.)

![A year in review from the demo's listening: minutes, first song, genres, the artist race, top songs, the listening clock and the summary card](images/demo-year-review.jpg)

![Preferences › Appearance › Logo in the demo: Pretend it's, with each holiday to choose](images/pretend-day.jpg)

Nothing of your own is read or changed: the demo keeps everything in a folder of its own, `openbar5000-demo` in your cache (`~/.cache` on Linux, `~/Library/Caches` on macOS, `%LOCALAPPDATA%` on Windows). Its settings and listening are made fresh every time it starts, so it always starts the same; the songs are made once (a few seconds), and kept.

## The remote control

Started with `OPENBAR5000_CONTROL` set, Openbar5000 listens on `127.0.0.1` (this computer only) for commands, one JSON object per line, and answers each with one line:

```
OPENBAR5000_CONTROL=47500 cargo run -p app
echo '{"cmd": "status"}' | nc 127.0.0.1 47500
```

Without the variable it doesn't listen at all. With `OPENBAR5000_CONTROL_TOKEN` set as well, every request must carry it as `"token"`, so no other program on the computer can drive the app; the MCP server below sets a new random one each launch. Anything that isn't JSON (a web page's request, for one) is hung up on before any of it is read as a command, lines are limited to 1 MB, and every number is checked, so a bad request gets an error, never a crash. Commands are carried out through the windows' own buttons and menus, so what's tested is what a user gets. `{"cmd": "commands"}` lists them all: playback, opening files, opening windows and overlays, clicking and typing, resizing, screenshots, themes and plugins.

## The MCP server

`openbar5000-mcp` offers the remote control to AI agents as MCP tools: `launch`, `status`, `screenshot` (returned as an image), `playback`, `seek`, `volume`, `open`, `playlist`, `play_index`, `show`, `close`, `click`, `hover`, `scroll`, `key`, `resize`, `themes`, `theme`, `plugins`, `log` and `quit`.

For small details, such as a line cut off at the bottom of a page or something a pixel out of place, `screenshot` takes a `region` of a window and a `zoom` of up to 8 times, each pixel shown as a sharp block. `scroll` turns the mouse wheel over any point, to reach the end of a page.

1. Build both: `cargo build -p app -p openbar5000-mcp`.
2. The repository's `.mcp.json` registers it for Claude Code in this folder. For another client, run `target/debug/openbar5000-mcp` as a stdio MCP server.
3. Ask the agent to launch the app and try something.

`launch` starts the app with settings, a library and statistics of its own, in a temporary folder, so testing never touches yours (pass `isolated: false` to use them). `fresh: true` starts from empty settings, as on a first start. `plugins` copies a folder of plugins next to the app to try them. `log` shows the app's warnings, errors and panics.

The app is looked for next to the MCP server, or at `OPENBAR5000_BIN`.
