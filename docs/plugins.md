---
title: Writing plugins
tag: dev
---

# Writing plugins

> For developers. Plugins change how Openbar5000 looks, sounds and behaves, without waiting for a new release. This page explains how to write one: a Lua script, a theme pack, a native audio effect, or all three in one.

## What a plugin can do

- **Scripts** (Lua 5.4) react to what happens: a new song, play and pause, every second of listening. They can control playback, show messages, add items to the Plugins menu, run timers and keep their own data between runs.
- **Panels**: a script can add panels of its own, which people place in the window like the built-in ones.
- **Layouts**: whole window layouts, offered in View › Layouts.
- **Skins**: a whole new window, drawn as you like, in place of the classic one. They have [a page of their own](skins.md).
- **Themes**: any number of CSS themes, which appear in Preferences › Appearance like built-in ones.
- **Audio effects**: native libraries that process the sound before the equalizer, in the order you choose.
- **File formats**: native libraries that play file types the player doesn't know, or take over one it does.

Install them, switch them on and off, and put them in order in Preferences › Plugins. Every change applies at once: no restart.

![Preferences › Plugins: each plugin with what it brings, its permissions and how it’s doing](images/plugins.jpg)

## Your first plugin in two minutes

1. Open Preferences › Plugins and press Open Plugins Folder.
2. Make a folder in it called `hello`.
3. In that folder, make a file called `plugin.toml`:

```
id = "hello"
name = "Hello"
version = "1.0.0"
api = 1
permissions = ["tracks"]
script = "main.lua"
```

4. Next to it, make `main.lua`:

```
openbar.on("track", function(track)
  openbar.notify("Now playing: " .. track.title)
end)
```

5. Press Reload Plugins and play a song.

The Openbar5000 source has six more complete examples in `plugins/examples`: an intro skipper, a listening counter, a song announcer, a theme pack, a session panel with a layout that places it, and Shelf, a skin.

## The plugin folder

- **Windows**: `%APPDATA%\Openbar5000\plugins`
- **macOS**: `~/Library/Application Support/Openbar5000/plugins`
- **Linux**: `~/.local/share/openbar5000/plugins`

A `plugins` folder next to the Openbar5000 program works too, which is handy while developing. Each plugin is a folder of its own with a `plugin.toml` in it.

The Flatpak version on Linux can't see `~/.local/share/openbar5000/plugins` from inside its sandbox, so develop with a build you run directly (`cargo run -p app`).

## plugin.toml

```
id = "night-mode"           # small letters, digits, - and _
name = "Night Mode"         # shown in the plugin manager
version = "1.0.0"
author = "You"
description = "Dims the window and turns the music down after dark."
api = 1                     # the plugin API it's written for
permissions = ["playback", "menu"]
script = "main.lua"         # optional: a Lua script
themes = ["night.css"]      # optional: CSS themes
library = "my_effect"       # optional: a native audio effect

[[layouts]]                 # optional: window layouts, any number
name = "Night Desk"
file = "night-desk.json"

[[skins]]                   # optional: skins, any number (see Making skins)
name = "Night"
file = "night.slint"
```

Only `id`, `name` and `api` are needed. Files are relative to the plugin's folder and can't be outside it. For `library`, give the name without `lib` or an extension: Openbar5000 looks for `my_effect.dll`, `libmy_effect.so` or `libmy_effect.dylib` as the system names it, so one plugin folder can carry all three.

A misspelt field or permission is an error rather than being ignored, and the plugin manager says which one.

## Permissions

A script can only do what its plugin asks for:

- `playback`: play, pause, skip, seek and change the volume.
- `tracks`: see what's playing and the playlist.
- `menu`: add items to the Plugins menu.
- `panels`: add panels to the window.
- `playlist`: change the playlist and the queue.

Messages, timers, storage and the player's state (playing or not, the position, the volume) need no permission. Using something without its permission is an error that names the missing permission.

## Scripts

A script runs once when its plugin loads; that's where it sets itself up. After that, Openbar5000 calls the functions it registered.

### Events

`openbar.on(event, function)` calls the function each time the event happens. Several functions can listen to one event; they're called in the order they were added, and plugins higher in the list hear each event first.

- `start`: the plugins have loaded (also after a reload).
- `track`: a new song started. The function gets the track (needs `tracks`; without it, `nil`).
- `state`: playback started, paused or stopped. The function gets `"playing"`, `"paused"` or `"stopped"`.
- `second`: once a second while playing. The function gets the position in seconds.
- `quit`: the plugin is about to unload: the app is closing, or plugins are reloading. Save anything you need here.

### A track

A track is a table with `title`, `artist`, `album`, `album_artist`, `genre`, `date`, `path`, `track_number` (or `nil`) and `duration` in seconds.

### The player

- `openbar.state()`: `"playing"`, `"paused"` or `"stopped"`.
- `openbar.position()`: seconds into the song.
- `openbar.volume()`: from 0 to 1.
- `openbar.track()`: the song playing, or `nil` (needs `tracks`).
- `openbar.playlist()`: every track in the playlist, in order (needs `tracks`).

### Controlling playback

All need `playback`:

- `openbar.playback.play()`, `pause()`, `toggle()`, `stop()`, `next()`, `previous()`
- `openbar.playback.seek(seconds)`
- `openbar.playback.set_volume(volume)`: from 0 to 1.

These happen just after your function returns, exactly as if the user had pressed the button, so everything else in the app (statistics, media keys, Discord) follows along.

### Changing the playlist and the queue

All need `playlist`. Songs are counted from 1, as in the list `openbar.playlist()` gives:

- `openbar.playlist.play(n)`: plays song `n` now.
- `openbar.playlist.enqueue(n)`: adds song `n` to the end of the queue.
- `openbar.playlist.play_next(n)`: puts song `n` first in the queue.
- `openbar.playlist.remove(n)`: takes song `n` out of the playlist (only that song, whatever the user has selected).
- `openbar.playlist.clear_queue()`: empties the queue.

A number that isn't a song in the playlist is an error that says how many there are. Like playback, each change happens just after your function returns, in order. Each one is for the song that had that number when you asked, so `remove(1)` then `play(3)` plays what was the third song. If that song has gone by then, nothing is done.

```
-- Plugins > Queue a random song
openbar.menu.add("Queue a random song", function()
  local songs = openbar.playlist()
  if #songs > 0 then openbar.playlist.enqueue(math.random(#songs)) end
end)
```

### Messages and the menu

![The Plugins menu, with items from the example plugins](images/plugins-menu.jpg)

- `openbar.notify(text)`: shows a short message over the player for a few seconds.
- `openbar.menu.add(title, function)`: adds an item to the Plugins menu (needs `menu`; up to 20 per plugin).
- `openbar.log(...)` and `print(...)`: write to the plugin's log, shown under the plugin in the plugin manager and in the app's log.

### Panels

A panel is a part of the window your script fills: people place it like any built-in panel, in View › Edit Layout (right-click a panel, then Replace with), or your plugin's layout places it for them. You say what it shows as a list of parts, and Openbar5000 draws them in the user's theme. Panels need `panels`.

![The example session panel: a heading, big text, muted text, a separator, a progress bar and a button](images/plugin-panel.jpg)

- `openbar.panel.add(id, title, options)`: adds a panel and returns it. `id` is letters, digits, `-` and `_`, unique within your plugin; `title` shows in menus. `options` is optional: `{ tab = "CLK" }` sets the up-to-three-letter label it has on a tab strip. Up to 4 panels per plugin.
- `panel.set(parts)`: what it shows now, replacing what it showed. Call it again whenever something changes; setting the same parts again costs nothing.

Each part is a table with a `type`:

- `{ type = "heading", text = "..." }`: a bold line.
- `{ type = "text", text = "...", style = "big" }`: text, wrapped to the panel's width. `style` is optional: `"big"` or `"muted"`.
- `{ type = "progress", value = 0.4 }`: a bar, filled from 0 to 1.
- `{ type = "button", text = "...", on_click = function() ... end }`: a button that calls your function.
- `{ type = "separator" }`: a thin line.

A panel shows up to 200 parts and scrolls when they don't fit.

```
local panel = openbar.panel.add("clock", "Clock", { tab = "CLK" })
openbar.every(1, function()
  panel.set({
    { type = "heading", text = "Time listened" },
    { type = "text", text = string.format("%d s", math.floor(openbar.position())), style = "big" },
  })
end)
```

If your plugin is switched off or removed, its panel keeps its place and says which plugin it needs, so people's layouts don't fall apart.

### Timers

- `openbar.after(seconds, function)`: calls the function once, after that long. Returns the timer's id.
- `openbar.every(seconds, function)`: calls it again and again, at least a tenth of a second apart. Returns the timer's id.
- `openbar.cancel(id)`: stops a timer.

A late timer runs once rather than catching up on every time it missed.

### Storage

- `openbar.storage.set(key, value)`: keeps text, a number or `true`/`false` between runs. `nil` removes the key.
- `openbar.storage.get(key)`: the value, or `nil`.

Each plugin has its own storage of up to 256 KB, saved as you go.

### Plugin information

- `openbar.plugin.id`: your plugin's id.
- `openbar.api_version`: the plugin API version, `1`.

## What scripts can't do

Scripts run in a sandbox. They have Lua's `string`, `table`, `math` and `utf8` libraries, but no `io`, `os`, `require` or `load`: a script can't read or write files, run programs or load other code. That's what makes a script safe to try.

Scripts are also kept from slowing the player down:

- Each call may run for a quarter of a second (a second for the first run). One that takes longer is stopped with an error, so a mistake like an endless loop can't freeze the app.
- A script may use up to 32 MB of memory.
- After 10 errors, a script is switched off until the next reload, and the plugin manager shows its last error.

## Layouts

A layout is the whole window's arrangement of panels. Your plugin can bring any number; they appear in View › Layouts as "name (your plugin)", next to the built-in ones. Choosing one keeps the user's own arrangement as My Layout, so they can always go back.

You don't write a layout by hand:

1. Arrange the window as you want it, in View › Edit Layout. To place your plugin's panels, switch your plugin on first.
2. Choose View › Layouts › Save Layout to File, and save it in your plugin's folder.
3. Name it in `plugin.toml` with a `[[layouts]]` table, as above.

To try a layout file without a plugin, use View › Layouts › Open Layout File. A layout file that can't be read stops the plugin from loading, and the plugin manager says which file.

## Native audio effects

For sound processing, a plugin can carry a native library: Rust, C, or anything that can export a C function. Native code runs at full speed but isn't sandboxed, so a plugin with a library starts switched off: it runs only once the user switches it on in Preferences › Plugins (remembered from then on), and the plugin manager says why it's off.

### How it fits together

- **plugin-api** (`crates/plugin-api`) is the crate an effect builds against. It describes each service as a `#[repr(C)]` table of `extern "C"` functions plus an opaque instance pointer, so a plugin and the app don't need the same Rust compiler version.
- **plugin-host** (`crates/plugin-host`) loads the library, checks its version, and wraps its services so the engine uses them like built-in ones.
- **plugins/gain-dsp** is a complete working example: a fixed-volume effect.

An effect (a DSP service) changes interleaved 32-bit float audio in place. It implements `name`, `process`, `reset` and `destroy`. Effects run on the playback thread, before the equalizer, in the plugins' order.

### Make one

1. Create a library crate with `crate-type = ["cdylib"]` and depend on `plugin-api`. The easiest start is copying `plugins/gain-dsp`.
2. Write the service functions as `unsafe extern "C" fn`, and put them in a `static DspVtable` whose `header` is `AbiHeader::new(std::mem::size_of::<DspVtable>())`.
3. Write a `create_dsp` function that allocates your state (for example with `Box::into_raw`) and returns a `ServiceHandle` with it and your vtable. Free the state in `destroy`.
4. Fill in a `static PluginManifest`: your effect's name and version, the host versions it supports (`min_host_abi`, `max_host_abi`), and `create_dsp`.
5. Export the entry point. It must be called exactly `openbar5000_plugin_entry`, and it returns your manifest, or null if it can't work with the host's version:

```
#[no_mangle]
pub extern "C" fn openbar5000_plugin_entry(host_abi_version: u32) -> *const PluginManifest {
    if plugin_api::abi::abi_major(host_abi_version) != plugin_api::abi::abi_major(ABI_VERSION) {
        return std::ptr::null();
    }
    &MANIFEST
}
```

6. Build it (`cargo build --release`), put the library in a plugin folder with a `plugin.toml` that names it in `library`, and reload.

A library dropped straight into the plugins folder, without a folder or manifest, loads too, as a plugin named after the file.

### Rules an effect must follow

- **Never panic across the boundary.** A panic inside an `extern "C"` function ends the whole app. Catch errors instead.
- **Return only the listed status codes** (`AbiStatus`): any other number is undefined behaviour.
- **Stay within the buffers you're given.** `name` must not write more than `out_capacity` bytes.
- **`process` runs on the playback thread.** Keep it fast: no file or network access, no locks that could wait, and no allocating if you can avoid it.
- **`reset` clears your state** (filter history and the like): it's called when your effect is put in the chain.
- **`destroy` is called exactly once** for each instance; free everything there.

### Try it without the app

```
cargo build --release -p gain-dsp
cargo run -p plugin-host --example load_plugin -- target/release/libgain_dsp.so
```

On Windows the file is `gain_dsp.dll`, and on macOS `libgain_dsp.dylib`. The example loads the plugin, prints its name and version, and runs its effect on a few samples.

## Native file formats

A native library can also bring a decoder, which plays a file type. Its `plugin.toml` names the types it plays:

```
id = "tone-decoder"
name = "Tone Files"
api = 1
library = "tone_decoder"
formats = ["tone"]
```

While the plugin runs, files of those types are songs like any other: the library scan finds them, File › Open offers them, and they play, seek and crossfade like built-in formats. Their length, sample rate and bit depth come from your decoder; the title is the file name, unless the type has tags the player already reads. When the plugin is switched on or off, the library looks through its folders again.

**plugins/tone-decoder** is a complete example. It plays `.tone` files: a text file with `440 2` in it plays a 440 Hz tone for 2 seconds.

- A decoder implements `open` (the file's path, as UTF-8 bytes; returns its sample rate, channels, bit depth and length), `next_frame` (fills a buffer with interleaved 32-bit float samples), `seek`, `info` and `destroy`. Return `EndOfStream` when the song is over.
- `create_decoder` is called once for each song the player opens, and it may be called from several threads: the song playing, the next one crossfading in, its waveform and its loudness each have their own decoder. Keep each instance's state in the instance.
- A plugin can take over a built-in type (`formats = ["mp3"]`). A file your decoder can't open is still tried with the built-in decoder, so a plugin never makes a song unplayable that played before.
- If two plugins play the same type, the one later in the plugin order wins.
- `formats` needs `library`, and each type is letters and digits, without the dot. `cue` can't be taken: CUE sheets are read by the player itself.

The rules for effects apply here too, except that a decoder may read its file: that's what it's for.

## Compatibility

The plugin API version is `api = 1`. Within a version, new functions and events may be added, but nothing a plugin relies on is changed or taken away. A plugin made for another version isn't loaded, and the plugin manager says why.

For native effects, the binary interface version is `ABI_VERSION` (major and minor). The tables only ever grow: new functions are added at the end, never reordered or removed. A change to the major version means effects must be rebuilt.

## Trust

Scripts and themes are sandboxed and can only do what their permissions allow. Native libraries are ordinary code running inside the app, with the same access to your computer as Openbar5000 itself: only install those you trust.
