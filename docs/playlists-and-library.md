---
title: Playlists and the library
---

# Playlists and the library

## Playlists

![The playlist, grouped by album, with the search below it](images/playlist.jpg)

- **File › New Playlist** makes a new one. **File › Playlist Manager** lists them all, to rename, delete and switch between them.
- Right-click a song for **Send to Playlist**, **Cut**, **Copy**, **Remove**, **Open containing folder**, **Properties** and more.
- **Edit › Clear Playlist** empties the playlist you're in.
- **Share Album** copies an album's track list, ready to paste.

## Playlist files

Playlists can be brought in from other players and taken to them, as **M3U** (`.m3u`, `.m3u8`) or **PLS** (`.pls`) files. Nearly every music player, phone and car stereo reads these.

- **File › Import Playlist…** (or the playlist summary's menu) makes a new playlist from one, named after the file, and shows it. Songs the file lists that aren't on this computer any more, and web radio streams, are left out. A notice says how many.
- **File › Export Playlist…** saves the playlist shown as one, with each song's artist, title and length. Choose the format with the file type in the dialog; M3U8 is the default. Songs in the same folder as the file, or below it, are saved relative to it, so the folder still works when it's copied elsewhere.

Songs from a [CUE sheet](playback.md#cue-sheets) are saved the way Openbar5000 names them (`Album.cue/3`). Openbar5000 reads them back as those songs, but other players can't play them.

## Grouping and sorting

The playlist can show songs under album headers (**album view**) or one per row (**list view**): **Preferences › Appearance**.

Right-click the playlist for:

- **Grouping**: by artist, by artist / album, by artist / album / disc number (the default), by path or by date.
- **Sort**: by album, artist, file path, title, track number or date, or **Randomize** and **Reverse**.
- **Collapse/Expand** album groups.

**Smart grouping** (Preferences › Appearance) keeps albums together despite messy tags, like "feat." credits or small name differences, and puts their tracks in order. Untagged files group by folder.

The search box above the playlist filters it as you type.

## Song details

**Properties** (right-click a song, or **Edit › Properties**) shows a song's tags and technical details, and lets you edit the tags.

## Covers from the folder

A song without a cover of its own shows the picture in its folder: `cover.jpg`, `folder.jpg`, `front.jpg`, `album.jpg` or `albumart.jpg` (or `.png`, `.jpeg`), as rippers and other players save it. For an album split into disc folders (`CD1`, `Disc 2`), the picture in the folder above is used. A song's own cover always wins.

## The media library

Add your music folders in **Preferences › Media Library**. Openbar5000 watches them, so new music shows up by itself. In the **Library** panel:

- Double-click (or right-click › **Play**) to play.
- Right-click › **Add to playlist** to add to the playlist you're in.
- Right-click › **Rescan library** to look through the folders again, or **Music folders** to change them.

## Next

- [Layout and panels](layout-and-panels.md)
