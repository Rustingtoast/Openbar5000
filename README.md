# Openbar5000

Openbar5000 is an open-source, cross-platform (Windows, macOS, Linux) alternative to foobar2000, built in Rust with a [Slint](https://slint.dev) UI. It aims to look and feel as close to foobar2000 as practical while using a plugin architecture of its own (not binary-compatible with real foobar2000 components).

## Features

- Cross-platform audio playback (FLAC, MP3, WAV, AIFF, CAF, Ogg Vorbis, Opus, AAC, ALAC, MP2, Matroska/WebM audio, via [Symphonia](https://github.com/pdeljanov/Symphonia) and its pure-Rust Opus decoder); encoder delay and padding left out for gapless playback
- Album-art, grouped playlist view with search
- Real waveform seekbar (decoded peak data, not a mockup)
- Even loudness across songs (ReplayGain tags, or measured once with BS.1770), per song or per album, or off; ReplayGain tags written into files and CUE sheets (right-click › ReplayGain)
- Crossfade (equal power, 1-12 s, on by default and can be switched off; songs of one album run straight on unless asked)
- CUE sheets: an album ripped as one file plays as its songs, with their tags from the sheet (a `.cue` next to it, or inside the FLAC), editable in Properties
- Covers from the folder (`cover.jpg`, `folder.jpg`...) and lyrics from `.lrc` files for songs without their own
- Playlist import and export as M3U/M3U8 and PLS files
- Global hotkeys (Windows, macOS, X11), recorded in Preferences
- Renaming files by their tags (`%tracknumber% - %title%`), their play history following them
- A converter to FLAC or WAV (lossless, tags and cover kept; a CUE album split into its songs)
- Auto-playlists: a playlist that's a search of the library (most played, not heard for a year, a genre and decade...), kept up to date
- Stop after current, and shuffle by album (whole albums in a random order)
- Last.fm scrobbling, on top of the built-in statistics, with plays made offline sent later
- Live spectrum analyzer (real FFT, with channel/amplitude/FFT-size/peak-gravity settings)
- Dark/Light/One Dark/Dracula themes, plus fully custom user-defined themes
- Shuffle (fair-cycle: every track plays once before any repeat) and a 3-state Repeat (off → repeat queue → repeat track, with a "1" badge), mutually exclusive, in the transport bar
- Discord Rich Presence ("Listening to \<track\>")
- A now-playing file for OBS stream overlays, compatible with foobar2000's foo_np_simple
- Plugins: Lua scripts (react to songs, control playback and the playlist, add menu items and panels), skins that replace the whole window, themes and layouts, and native libraries for audio effects and new file formats. See [Writing plugins](docs/plugins.md), and [#54](https://github.com/Rustingtoast/Openbar5000/issues/54) for where the plugin system is going
- Reopens where it was closed: same screen, position, size and maximized state (or its default place, if the screens have changed since)
- A crash report window: if Openbar5000 ever crashes, it shows what happened, ready to copy into an issue (see [Crash reports](#crash-reports))

## Install

Download the installer for your system from the
[latest release](https://github.com/Rustingtoast/Openbar5000/releases/latest):

| System | Download |
|---|---|
| Windows (64-bit) | [Openbar5000-Windows-x64.msi](https://github.com/Rustingtoast/Openbar5000/releases/latest/download/Openbar5000-Windows-x64.msi) |
| macOS (Intel and Apple Silicon) | [Openbar5000-macOS-universal.dmg](https://github.com/Rustingtoast/Openbar5000/releases/latest/download/Openbar5000-macOS-universal.dmg) |
| Linux (Flatpak, x86_64) | [Openbar5000-Linux-x86_64.flatpak](https://github.com/Rustingtoast/Openbar5000/releases/latest/download/Openbar5000-Linux-x86_64.flatpak) |
| Linux (Flatpak, ARM64) | [Openbar5000-Linux-aarch64.flatpak](https://github.com/Rustingtoast/Openbar5000/releases/latest/download/Openbar5000-Linux-aarch64.flatpak) |

- **Windows**: open the `.msi` and follow the installer. The installer isn't
  signed yet, so Windows may say it "protected your PC": click **More info**,
  then **Run anyway**. To update, install a newer `.msi` over the old one.
- **macOS**: open the `.dmg` and drag Openbar5000 onto Applications. The app
  isn't notarized by Apple yet, so the first time it's blocked: go to
  **System Settings > Privacy & Security** and click **Open Anyway**.
- **Linux**: install with your software center by opening the file, or run:
  ```bash
  flatpak install --user Openbar5000-Linux-x86_64.flatpak
  ```
  Flatpak gets the runtime it needs from [Flathub](https://flathub.org/setup).
  Openbar5000 is then in your app menu, or run
  `flatpak run io.github.rustingtoast.Openbar5000`.

## Getting Started

Building from source, to work on Openbar5000. To just use it, see
[Install](#install).

### Prerequisites

- **Rust** (stable toolchain) via [rustup](https://rustup.rs)
- **macOS**: Xcode Command Line Tools (`xcode-select --install`)
- **Linux**: ALSA and windowing dev headers, e.g. on Debian/Ubuntu:
  ```bash
  sudo apt-get install -y build-essential pkg-config libasound2-dev \
      libxkbcommon-dev libxcb1-dev libx11-dev libxcursor-dev \
      libxrandr-dev libxi-dev libgl1-mesa-dev libfontconfig1-dev
  ```
- **Windows**: the MSVC build tools (installed automatically by `rustup` on Windows, or via [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/))

### Clone and build

```bash
git clone https://github.com/Rustingtoast/Openbar5000.git
cd Openbar5000
cargo build --workspace
```

### Run it

```bash
cargo run -p app
```

Or the demo, on a made-up library with two years of listening (nothing of your own is touched):

```bash
cargo run --bin demo
```

### Run the tests

```bash
cargo test --workspace
```

### Build a release binary

For a quick local release build:

```bash
cargo build --release -p app
```

For a packaged build placed under `dist/<platform>/`, use the scripts in [`compile/`](compile/) — see [`compile/README.md`](compile/README.md) for details and platform notes: an MSI installer on Windows, an `.app` bundle on a disk image on macOS, and a Flatpak on Linux. The same scripts make the release downloads, on GitHub Actions (see [Publishing a release](compile/README.md#publishing-a-release)).

## Discord Rich Presence

Openbar5000 can show the track you're currently listening to on your Discord
profile ("Listening to \<track\>"). It's off by default, in **Preferences →
Discord Rich Presence**.

### Adding it to Discord

Rich Presence is tied to a **Discord Application** — an identity you
register once in Discord's own developer portal, which supplies the
numeric **Client ID** Openbar5000 needs and, optionally, the icon/art shown
on your profile. Steps:

1. Go to the [Discord Developer Portal](https://discord.com/developers/applications) and log in with your Discord account.
2. Click **New Application**, give it a name (e.g. "Openbar5000"), and create it.
3. On the **General Information** page, copy the **Application ID**.
4. In Openbar5000, open **Preferences → Discord Rich Presence**, paste that ID into **Client ID**, and check **Enable Discord Rich Presence**. The status line below flips to "Connected" once it finds Discord running.
5. *(Optional)* Under **Rich Presence → Art Assets** in that application, upload images named exactly `logo`, `play`, and `pause` (square, ideally 1024×1024 for `logo`, at least 32×32 for the others) to show real artwork and a play/pause badge instead of plain text.

`DEFAULT_CLIENT_ID` in `crates/app/src/discord_presence.rs` is a project-wide
fallback: if it's set to a real Application ID (registered once by the
project, rather than by each person running the app), Openbar5000 auto-fills
it into the Client ID field the moment Rich Presence is first enabled with
that field still empty, so most people never have to do steps 1-3
themselves — it's still a plain, editable field, so pointing it at a
personal application instead just means typing over it. It ships empty,
since a working Client ID can't be generated — it's inherently tied to
whoever registers it in the portal above.

This all works by speaking Discord's own local IPC protocol directly — no
Discord-side approval needed.

## Last.fm

Openbar5000 can scrobble to Last.fm (**Preferences → Integrations →
Last.fm**), on top of its own statistics, which keep counting either way.
See [the guide](docs/integrations.md#lastfm) for how it works for users.

Last.fm's API wants each app to have an API account (a key and a shared
secret). Release builds get the project's from the repository secrets
`LASTFM_API_KEY` and `LASTFM_API_SECRET`, passed to the compiler as
`OPENBAR5000_LASTFM_API_KEY` and `OPENBAR5000_LASTFM_API_SECRET` (see
`.github/workflows/release.yml`; the Flatpak gets them through cargo's
`[env]` config, see `compile/build-flatpak.sh`). To build with one
yourself, set those two variables when running `cargo build`. Built without
one, the app asks the user for their own, made at
<https://www.last.fm/api/account/create>.

As with every open-source scrobbler, the secret can be read out of the
program: Last.fm's desktop authentication expects that, and it only
identifies the app; each user's own permission is the session key they
grant in their browser.

## Now playing in OBS

Openbar5000 can keep what's playing in a small JSON file for a stream
overlay to show: artist, album, title, track number, elapsed and total time,
and the track's folder (so an overlay can show its `folder.jpg`). It writes
the same format as foobar2000's **foo_np_simple**, so overlays made for it
work as they are, such as the "nowplaying" OBS browser source from
[issue #2](https://github.com/Rustingtoast/Openbar5000/issues/2).

1. In **Preferences > Integrations > Now playing file (OBS)**, click
   **Choose…** and pick the `nowplaying.json` in the overlay's folder.
2. In OBS, add the overlay's HTML file as a **Browser** source (Local file).

The file is updated about once a second while a track plays, and shows
nothing playing when playback stops.

## Crash reports

If Openbar5000 crashes, a window opens with a report of what happened:
the version and system, the error, and the last lines of its log. To get
it fixed:

1. Click **Report on GitHub...**. It copies the report and opens a new
   issue.
2. Paste the report into the issue, and add what you were doing when it
   crashed, if you remember.

The report can contain file names from your music library, so look it
over before posting. **Copy Report** copies it without opening GitHub,
and **Restart Openbar5000** starts it again.

The window stays out of the way of whatever else is running. It doesn't
take focus: its task bar entry or Dock icon asks for attention instead.
On Windows, while a full-screen game or video is in front, it waits
until you leave it. It's drawn without the GPU, in case the graphics
driver was what failed.

Each report is also saved, the newest ten kept, in a `crash-reports`
folder next to the app's settings:

- **Windows**: `%APPDATA%\Openbar5000\crash-reports`
- **macOS**: `~/Library/Application Support/Openbar5000/crash-reports`
- **Linux**: `~/.var/app/io.github.rustingtoast.Openbar5000/config/openbar5000/crash-reports`
  (`~/.config/openbar5000/crash-reports` when run outside Flatpak)

How it works: a small second copy of Openbar5000 runs alongside it,
idle, and watches for it to crash. That way the report doesn't depend on
the crashed program. Setting the `OPENBAR5000_NO_CRASH_REPORTS`
environment variable turns this off, for running under a debugger or
profiler.

## Project layout

```
crates/
  plugin-api/    # native Rust plugin ABI (decoder/DSP/output service traits)
  plugin-host/   # dynamic plugin loading and discovery
  engine/        # playback engine: decode -> DSP -> output, playlist, waveform/spectrum analysis
  ui/            # Slint UI (.slint files) and Rust glue
  app/           # the `openbar5000` binary: wires the engine to the UI
  mcp/           # MCP server that drives the app, for testing (see docs/testing.md)
plugins/
  gain-dsp/      # example native plugin: an audio effect
  tone-decoder/  # example native plugin: a new file type (.tone)
  examples/      # example script, theme, layout and skin plugins
```

## Acknowledgments

Openbar5000's UI is built with [Slint](https://slint.dev) — a huge thanks
to the Slint team for a great Rust-native GUI toolkit, used here under its
Royalty-free license.

## License

Apache-2.0 — see [LICENSE](LICENSE).
