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

## Auto-playlists

An **auto-playlist** is a search of your media library that stays up to date: "the 50 most played", "never played", "jazz from before 1970". It's made anew each time you show it, and when the library changes.

**File › New Auto-Playlist...** makes one, starting with your most played songs, and opens the **Playlist Manager** with it chosen. Below the list, change its search and press Enter or **Apply**: the line under it says how many songs it finds, or what it didn't understand. Rename it like any playlist. Auto-playlists are marked **Auto** in the manager.

A search is words and conditions, all of which a song must match:

| Write | Finds |
|---|---|
| `miles blue` | songs with both words in the title, artist, album or genre |
| `"kind of blue"` | those words together |
| `artist:davis`, `album:`, `albumartist:`, `title:`, `genre:`, `path:` | the word in that field only (`path:` the file's folder or name) |
| `year>=1990`, `year:2001`, `track:1`, `disc:2` | by number: `:` is equal, and `<`, `<=`, `>`, `>=` |
| `plays:0`, `plays>10` | by how often you've played it |
| `length<4:00`, `length>600` | by length, as minutes:seconds or seconds |
| `played<30d`, `played>1y` | played within the last 30 days, or not for a year (or never); `h`, `d`, `w`, `m`, `y` |
| `-genre:rock`, `-live` | a `-` leaves out what it matches |
| `sort:plays`, `sort:-plays`, `sort:played`, `sort:year`, `sort:length`, `sort:title`, `sort:artist`, `sort:album`, `sort:random` | the order (a `-` turns it round); otherwise the library's order |
| `limit:50` | at most this many songs |

For example: `plays>0 sort:-plays limit:50` (the most played), `plays:0 sort:random limit:100` (100 songs you've never played), `genre:jazz year<1970`, `played>6m sort:-plays limit:30` (favourites you haven't heard for half a year).

Songs added to an auto-playlist by hand, or removed from it, are there until it's made anew.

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

## Renaming files by their tags

Select songs, right-click and choose **Rename by Tags…**. Type a **pattern** for the new names; the songs' names before and after show under it as you type. Press **Rename** (or Enter).

- Fields go between percent signs: `%title%`, `%artist%`, `%albumartist%`, `%album%`, `%tracknumber%` (two digits: 07), `%discnumber%`, `%date%`, `%year%`, `%genre%`, `%composer%`, `%filename%` (the name it has now).
- A part in square brackets is left out when a field in it is empty: `[%discnumber%.]%tracknumber% - %title%` gives "2.07 - Song" on a two-disc album and "07 - Song" on another.
- Files stay in their folders and keep their extension. Characters no file name may hold (`/ \ : * ? " < > |`) become `_`.
- A song's `.lrc` lyrics file is renamed with it. Its places in playlists, the media library, its play count and history, and its measured loudness all follow it, playing on if it's playing.
- A name that's taken is never written over: that song is left as it was, and the note says so. Songs of a CUE album aren't files of their own, so they're left too.
- The pattern is kept for next time.

## Converting songs

Select songs in the playlist, right-click and choose **Convert › to FLAC…** or **Convert › to WAV…**, then pick the folder the new files go into. The songs themselves are left as they are.

- **FLAC** is lossless and about half the size of WAV. **WAV** is plain audio that any program reads.
- Nothing is lost on the way. A lossless song (FLAC, WAV, AIFF, ALAC...) comes out the same, sample for sample, at its own bit depth (16 or 24 bits). A lossy one (MP3, AAC, Opus...) is written at 16 bits, which holds everything it has. Converting a lossy song to FLAC doesn't bring back what the lossy format left out.
- Tags, the front cover, lyrics and ReplayGain tags go along.
- A **CUE album** comes out as one file per song, named by number and title ("03 Song.flac"), with its tags from the sheet. This is how to split an album ripped as one file.
- A file of the same name already in the folder is never written over: the new one is named "Song (2).flac".
- Progress shows in the status bar. Quitting stops the conversion; the songs already done are kept.

## The media library

Add your music folders in **Preferences › Media Library**. Openbar5000 watches them, so new music shows up by itself. Hidden files and folders (names starting with a dot) are left out. In the **Library** panel:

- Double-click (or right-click › **Play**) to play.
- Right-click › **Add to playlist** to add to the playlist you're in.
- Right-click › **Rescan library** to look through the folders again, or **Music folders** to change them.

## Next

- [Layout and panels](layout-and-panels.md)
