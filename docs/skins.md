---
title: Making skins
tag: dev
---

# Making skins

> For developers and designers. A skin replaces Openbar5000's whole window with one you draw: your own layout, your own controls, your own progress bar. It plays the same music in the same player; only the look is yours.

![The Shelf skin: playlists on the left, the songs grouped by album, what's playing on the right, and the controls along the bottom](images/skin-shelf.jpg)

The picture is **Shelf**, the example skin in `plugins/examples/shelf-skin`. It's one file of about 600 lines, and everything in it can be changed.

## What a skin is

A skin is a [Slint](https://slint.dev) file that a plugin brings. Slint is the language Openbar5000's own window is written in: you describe what's on screen, and it stays up to date by itself. Openbar5000 compiles the skin while it runs, so you need no compiler, no Rust and no build step: save the file, and the window changes.

A skin can:

- lay out everything as it likes: sidebars, cards, big covers, a bar along the bottom, or nothing but a play button
- show what's playing, the position, the playlist (grouped by album), the user's playlists, the queue, what comes next, and the lyrics, line by line
- play, pause, skip, seek, set the volume, shuffle, repeat, play a song, queue it, and switch playlists
- follow the user's theme, or use colours of its own

## What the user always keeps

Whatever a skin does, the user can always get back:

- **The menu bar** is always there, above the skin: File, Playback, View, Plugins, Help. Preferences and every other window stay one click away.
- **View › Skin** lists the skins there are, with Classic first.
- **Ctrl+Shift+K** (Cmd+Shift+K on a Mac) goes back to the classic window from any skin, even one that takes every key.

![View › Skin in a skin's menu bar: Classic, with its shortcut, and the skin showing](images/skin-menu.jpg)

The user picks a skin in **Preferences › Appearance › Skin**, or in View › Skin. It's remembered, and shown again the next time the app starts.

## Your first skin

1. Open Preferences › Plugins and press Open Plugins Folder.
2. Make a folder called `my-skin`, and in it a `plugin.toml`:

```
id = "my-skin"
name = "My Skin"
version = "1.0.0"
api = 1

[[skins]]
name = "My Skin"
file = "skin.slint"
```

3. Next to it, make `skin.slint`:

```
import { Player, Colors } from "@openbar";

export component Skin inherits Rectangle {
    background: Colors.background;

    VerticalLayout {
        alignment: center;
        spacing: 12px;

        Text {
            text: Player.title;
            color: Colors.text;
            font-size: 28px;
            horizontal-alignment: center;
        }
        Text {
            text: Player.artist;
            color: Colors.text-muted;
            horizontal-alignment: center;
        }
        TouchArea {
            height: 48px;
            clicked => { Player.play-pause(); }
            Text {
                text: Player.playing ? "Pause" : "Play";
                color: Colors.accent;
                font-size: 20px;
            }
        }
    }
}
```

4. Press Reload Plugins, then choose **My Skin** in Preferences › Appearance › Skin.

Leave the skin showing while you work on it. Every time you save the file (or any file in its folder), Openbar5000 compiles it again and puts it in place, within a second.

The rules are few:

- The file exports a component named `Skin`. It isn't a `Window`: Openbar5000 puts it in one, with the menu bar above it.
- Everything about the player comes from `@openbar` (see The skin API, below).
- A skin can import its own `.slint` files and pictures from its folder, as any Slint file can: `import { Card } from "card.slint";` and `@image-url("cover.png")`.

## When something's wrong

A skin that doesn't compile never takes the player down. Openbar5000 shows the classic window, keeps the skin chosen, and says what's wrong, file, line and column, in Preferences › Appearance under the Skin choice:

```
My Skin: skin.slint:14:9: Unknown property colour in Text
```

Fix it and save: the skin appears by itself.

If you break a skin while it's showing, the last version that worked stays on screen, and a strip along the bottom of the window says what's wrong with the new one. Save a fix and it goes.

![A skin saved with a typo: the strip says which file, line and column, and what's wrong](images/skin-error.jpg)

A skin whose plugin is switched off or removed gives the classic window back, and Preferences says why.

## The skin API

Openbar5000 writes the whole API, with a comment on every part, to `skin-api/openbar.slint` in its settings folder (see [Troubleshooting](troubleshooting.md) for where that is). Open it next to your skin; it's the reference. This is a summary.

### Player: the song playing

- `title`, `artist`, `album` (string): The song playing.
- `cover` (image): Its cover.
- `has-cover` (bool): False when it has none: show a placeholder of your own.
- `playing` (bool): Playing, rather than paused or stopped.
- `position`, `duration` (float): In seconds.
- `position-text`, `duration-text` (string): As the app shows them: "1:07".

### Player: playback settings

- `volume` (float): 0 to 1.
- `muted` (bool)
- `shuffle` (bool)
- `repeat` (string): "off", "all" (the playlist) or "one" (this song).

### Player: the playlist, the playlists, the queue

- `playlist-name` (string): The playlist shown.
- `playlist` ([Row]): Its songs, under a header for each album.
- `playlist-summary` (string): Like "16 tracks, Length: 30:32".
- `playlists` ([Playlist]): The user's playlists: `title`, and `current` for the one shown.
- `has-now`, `now` (bool, Track): Whether something's playing, and what.
- `queued` ([Track]): What the user queued: it plays next.
- `upcoming` ([Track]): Where the playlist goes on after the queue.
- `playing-from` (string): The playlist that's playing.

A `Row` is either a song or an album header. A song has `track-index` (its place, for `play-row`), `track-number`, `title`, `artist`, `album`, `duration` and `is-current`. A header has `is-header` set, and `group-title` (the artist), `group-subtitle` (the album), `group-info` ("FLAC | 8 Tracks"), `group-date`, `cover` and `has-cover`.

A `Track` has `title`, `artist`, `duration`, `cover` and `has-cover`.

### Player: lyrics

- `lyrics` ([Lyric]): The lines (`text`).
- `lyric-line` (int): The line being sung, -1 before the first.
- `lyrics-synced` (bool): Whether they have times (else `lyric-line` doesn't move).
- `lyrics-status` (string): Why there are none, when there aren't: "Nothing playing", ...

### Player: what a skin can do

- `play-pause()`, `stop()`, `next()`, `previous()`: As the buttons do.
- `seek(seconds)`: Moves to that point in the song.
- `set-volume(level)`: 0 to 1.
- `toggle-mute()`, `toggle-shuffle()`
- `cycle-repeat()`: Off, then all, then one, then off.
- `play-row(index)`: Plays a song of `playlist`, by its `track-index`.
- `add-to-queue(index)`, `play-next(index)`: Queues it, at the end or first.
- `choose-playlist(index)`: Shows another of `playlists`.
- `play-queued(index)`, `play-upcoming(index)`, `remove-queued(index)`: For a song in `queued` or `upcoming`.
- `open-files()`, `open-preferences()`: Opens those windows.
- `classic()`: Back to the classic window, as Ctrl+Shift+K.

Treat `Player` as read-only: Openbar5000 writes over it whenever the player changes. To change something, call a callback, and the property follows.

A number out of range (`play-row(999)`, `set-volume(7)`) is ignored or clamped, as the classic window's own buttons would have it.

### Colors: the user's theme

`background`, `surface` (cards and bars), `sunken` (wells and lists), `text`, `text-muted`, `accent` and `accent-text` (text on the accent colour). They change when the user picks another theme. A skin that has its own look can ignore them.

## A progress bar of your own

The classic window's progress bar is one way to draw `position` over `duration`. In a skin, it's yours. This is Shelf's, a little shortened: a thin line that thickens and grows a knob under the mouse, follows a drag, and seeks where it's let go:

```
component ProgressBar inherits Rectangle {
    in property <float> position;
    in property <float> duration;
    callback seek(float);
    height: 16px;
    property <float> shown: touch.pressed ? Math.clamp(touch.mouse-x / self.width, 0, 1)
        : root.duration > 0 ? Math.clamp(root.position / root.duration, 0, 1) : 0;
    property <bool> hot: touch.has-hover || touch.pressed;

    Rectangle {  // the line
        y: (parent.height - self.height) / 2;
        height: root.hot ? 6px : 4px;
        border-radius: self.height / 2;
        background: Colors.text.transparentize(0.75);
        Rectangle {  // what's played
            x: 0;
            width: parent.width * root.shown;
            border-radius: parent.border-radius;
            background: root.hot ? Colors.accent : Colors.text;
        }
    }
    if root.hot: Rectangle {  // the knob
        x: parent.width * root.shown - self.width / 2;
        y: (parent.height - self.height) / 2;
        width: 12px;
        height: 12px;
        border-radius: 6px;
        background: Colors.text;
    }
    touch := TouchArea {
        pointer-event(event) => {
            if event.kind == PointerEventKind.up && root.duration > 0 {
                root.seek(Math.clamp(self.mouse-x / root.width, 0, 1) * root.duration);
            }
        }
    }
}
```

In the skin, it's given the player's position and passes the seek on:

```
ProgressBar {
    position: Player.position;
    duration: Player.duration;
    seek(at) => { Player.seek(at); }
}
```

Anything Slint can draw goes: a circle around the cover, a waveform of bars, a needle on a dial.

## Tips

- **Start from Shelf.** Copy `plugins/examples/shelf-skin` to your plugins folder, rename the `id` and the skin, and change it bit by bit, watching it change.
- **Narrow windows.** The user can make the window any size from 360 × 240. Shelf hides its right column below 900 pixels wide; use `root.width` the same way.
- **Long lists.** Put `playlist` in a `ListView` (from `std-widgets.slint`), as Shelf does, rather than a `for` in a `ScrollView`: a `ListView` only makes the rows on screen, so a playlist of 10,000 songs scrolls smoothly even on an older laptop.
- **Fonts and icons.** Ship them in the skin's folder and import them; nothing has to be installed.
- **Keys.** A skin can take keys with a `FocusScope`, all but Ctrl+Shift+K.

## Compatibility

The API has a version: this is version 1. Within a version, things are only ever added to it, never changed or taken away, so a skin made today keeps working. A skin is compiled with the Slint version Openbar5000 is built with (1.18), so stick to what [Slint's documentation](https://slint.dev/releases/1.18.1/docs/slint/) for that version describes.

A skin is UI only: it can't read files, reach the internet or run code outside its window. For that, give the plugin a script too (see [Writing plugins](plugins.md)); one plugin can bring both.
