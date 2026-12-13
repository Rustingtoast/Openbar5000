---
title: New to music players?
---

# New to music players?

If you've only ever listened to music in an app like Spotify or YouTube, a player for your own files works a little differently. This page explains the ideas the rest of this guide takes for granted. Nothing here can break anything, so try things as you read.

## Your own music files

Openbar5000 plays music **files**: songs you have on your computer, a USB stick or a network drive. It doesn't stream from the internet.

Music files come in a few **formats**, shown by the end of their name:

- **MP3** (`.mp3`), **AAC** (`.m4a`, `.aac`), **Ogg Vorbis** (`.ogg`) and **Opus** (`.opus`): small files that sound very close to the original.
- **FLAC** (`.flac`), **ALAC** (`.m4a`), **WAV** (`.wav`), **AIFF** (`.aiff`, `.aif`) and **CAF** (`.caf`): bigger files that keep the sound exactly as it was recorded ("lossless").
- Less common: **Matroska** and **WebM** audio (`.mka`, `.webm`) and **MP2** (`.mp2`).

Openbar5000 plays all of them. (APE and WavPack files aren't played yet.) Music you bought as downloads, ripped from your own CDs, or recorded yourself is usually in one of these. [Plugins](plugins.md#native-file-formats) can add more formats.

## Tags: what a song knows about itself

Inside each music file there is a little label, its **tags**: the song's title, the artist, the album, its track number, the year, and often the album cover and the lyrics. Openbar5000 reads the tags to show the song's name and cover, and to put an album's songs together and in order.

When a song shows up with the wrong name, or an album is split in two, the tags are usually the cause. You can fix them yourself: right-click the song and choose **Properties**. Files with no tags at all are shown by their file name, and grouped by their folder.

## Playlist, library and queue

These three words come up everywhere, so here is what each one means.

![The playlist, with songs grouped under their albums](images/playlist.jpg)

- **The playlist** is the list of songs you're playing from, in order: like a mixtape. You can have as many playlists as you like ("Running", "Sunday morning", ...) and switch between them. Adding a song to a playlist never moves or copies the file; the playlist only points to it.
- **The library** is all your music, found in the folders you point Openbar5000 to. You browse it in the **Library** panel and pick from it to play or to add to a playlist.
- **The queue** ("Up next") is a short list of songs to play next, before the playlist carries on. Right-click a song and choose **Add to playback queue**. It's for "play this one next" without changing your playlist.

![The queue: the song playing, the songs you queued, and what plays after them](images/queue.jpg)

## Playing: shuffle and repeat

- **Double-click** a song to play it. The buttons at the bottom play, pause, and go to the next or previous song. The media keys on your keyboard work too.
- **Shuffle** plays the playlist in a random order, every song once before any plays again.
- **Playback › Shuffle by Album** makes Shuffle pick whole albums instead of single songs: a random album plays from start to finish, then another. Songs without an album tag go together by folder. It stays on until you turn it off.
- **Playback › Stop After Current** (also in a song's right-click menu) stops when the song playing ends, instead of going on. It then turns itself off; press Play to go on with the next song.
- **Repeat** has three settings, changed by clicking it: off (stop at the end of the playlist), repeat the whole playlist, and repeat one song (shown with a small "1").
- The **seek bar** shows how far into the song you are. Click anywhere on it to jump there.
- **Playback › Sleep Timer** fades the music out and pauses it after a while: pick 15 minutes to 2 hours, or enter any time up to 12 hours. While it runs, the menu item shows the time left; open it again to set a new time or turn it off. The volume is back where it was for the next time you play.

## The window

![The main window while playing](images/player.jpg)

The window is made of **panels**: the playlist, the song playing, the album cover, the lyrics, the waveform (the song's loudness drawn over its length, which you can click to jump), the spectrum (bars that move with the music), and more. You can move them, resize them and swap them for others in **View › Edit Layout**, or pick a ready-made arrangement in **View › Layouts**. See [Layout and panels](layout-and-panels.md).

If something disappears, **View › Reset Layout** brings the window back to how it started.

## Lyrics

Many music files have their lyrics in their tags. The **Lyrics** panel shows them, and if they're **synced** (each line stamped with its time) the line being sung lights up as the song plays. A song without lyrics shows **Add lyrics**, to type or paste them in. See [Vinyl, lyrics and the equalizer](vinyl-lyrics-equalizer.md).

## The equalizer

An **equalizer** turns certain pitches up or down: more bass, clearer voices, softer treble. It's off at first. Turn it on in **Playback › Equalizer**, and start from one of its presets.

## Plugins

**Plugins** are add-ons that other people make: new themes, panels, whole new looks for the window, or extras like an intro skipper. **Preferences › Plugins** lists the ones you have, to switch them on and off; to add one, press **Open Plugins Folder** there, put the plugin's folder in it, and press **Reload Plugins**. Most plugins are scripts that can't touch your files, and one that keeps failing is switched off by itself. A plugin that brings its own sound processing starts switched off, because that code isn't fenced in the same way: only switch it on if you trust where it came from.

## Where to go next

- [Getting started](getting-started.md): install, add your music, play.
- [Playlists and the library](playlists-and-library.md): everything about playlists.
- [Troubleshooting](troubleshooting.md): when something doesn't work.

## Words used in this guide

- **Album artist**: the artist an album is filed under, when its songs have different artists (a compilation, or "feat." guests).
- **Bitrate**: how much data a second of the song takes. Higher is usually better sound, in a bigger file.
- **Crossfade**: the next song fading in as the one playing fades out. See [Crossfade](playback.md#crossfade).
- **CUE sheet**: a small `.cue` file saying where each song starts in an album ripped as one audio file. See [CUE sheets](playback.md#cue-sheets).
- **Grouping**: showing a playlist's songs under album (or artist) headers.
- **Lossless**: a format that keeps the sound exactly (FLAC, ALAC, WAV).
- **Panel**: one part of the window, such as the playlist or the lyrics.
- **ReplayGain**: tags saying how loud a song is, so players can play every song at the same loudness. See [Even loudness](playback.md#even-loudness); Openbar5000 can also [write them](playback.md#writing-replaygain-tags).
- **Skin**: a whole different window design, from a plugin. **Ctrl+Shift+K** (**Cmd+Shift+K** on a Mac) always brings back the classic one.
- **Tags**: the details stored inside a music file (title, artist, album, cover, lyrics).
- **Theme**: the colours of the window. See [Themes](themes.md).
