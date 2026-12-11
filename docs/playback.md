---
title: Even loudness, crossfade and CUE sheets
---

# Even loudness, crossfade and CUE sheets

These are in **Preferences › Output**, under the audio device.

## Even loudness

Songs come mastered at very different loudness: an old jazz record can be much quieter than a new pop single. **Even loudness** turns each song up or down so they all play at about the same loudness, and you don't have to reach for the volume between them.

Choose how in **Even out**:

- **Per song** (the default): every song is brought to the same loudness.
- **Per album**: each album is brought to the same loudness, and its songs keep their loudness relative to each other, as the album was mixed. A quiet intro stays quiet. This needs album loudness tags (see below); songs without them are evened out per song.
- **Off**: songs play exactly as they are.

Where does the loudness come from?

- **ReplayGain tags**, when a song has them. Tools such as foobar2000, MusicBrainz Picard and beets write them. They're read with the rest of the song's tags, so tagged songs need no work at all.
- Otherwise Openbar5000 **measures the song itself**, using the same method ReplayGain 2.0 uses (ITU-R BS.1770). This happens in the background, for the song playing and the one coming next, so the next song is usually ready before it starts. Each song is measured once: the result is kept, and measured again only if the file changes.

A song is never turned up so far that it would clip (distort): if its loudest moment would go past full scale, it's turned up only as far as fits.

### Writing ReplayGain tags

Openbar5000's own measurements stay in the app. To put them into the files, where **Per album** and other players can use them too, select songs in the playlist, right-click and choose **ReplayGain**:

- **Scan as Albums (by Tags)**: each song's loudness, and each album's. Songs are grouped by album artist (or artist) and album; songs without an album tag are grouped by folder. An album's loudness is worked out from all its songs together, as ReplayGain does.
- **Scan Each Song**: only each song's own loudness. Album values already in the tags are kept.
- **Remove ReplayGain Tags**: takes them out.

Progress shows in the status bar, and a note says how many songs were written. The tags are the usual ones (`REPLAYGAIN_TRACK_GAIN -6.52 dB` and so on, at the -18 LUFS of ReplayGain 2.0), written into FLAC, MP3, WAV, AIFF and M4A files. For a CUE album they go into the `.cue` sheet, as EAC writes them. Other formats are reported as not written.

## Crossfade

With **Crossfade songs** ticked, as a song ends, the next one fades in under it: one fades out while the other fades in, without a gap between them. **Fade** sets how long that takes, from 1 to 12 seconds (5 at first). It's on by default: untick **Crossfade songs** to have each song start only once the last has ended.

- The fade keeps the loudness steady all the way through, so there's no dip in the middle.
- It happens when a song plays to its end. Skipping to another song changes at once.
- A song is never more than half fade, and a song too short for the fade starts without one.
- Songs of the same album don't crossfade unless you tick **Also between songs of the same album**: albums such as live recordings and DJ mixes are made to run from one song straight into the next.
- Songs in different formats (another sample rate, or mono and stereo) crossfade too.
- Pausing or seeking during a fade ends it: the new song plays on alone.

## CUE sheets

Some albums are ripped as **one audio file**, with a small text file next to it, a **CUE sheet** (`.cue`), saying where each song starts and what it's called. Openbar5000 plays such an album as its separate songs.

- **Open the `.cue` file** (File › Open), or add the folder it's in. The album shows up as its songs, each with its own title, number and length. The big audio file itself isn't added a second time.
- A `.flac` file with its sheet **inside** (a `CUESHEET` tag, or FLAC's own cue sheet) plays as its songs too: open the `.flac`. If there's also a `.cue` next to it, the `.cue` is used.
- The media library finds CUE albums in your music folders the same way.
- Each song plays just its own part of the file: its own progress bar, waveform, loudness and play count.
- Songs follow on without a gap, as on the disc.
- The tags come from the sheet: the album, artist, date, genre, comment, disc number, composer and each song's title and performer. Two discs of an album (`REM DISCNUMBER 1` and `2`) are told apart. Properties › Details shows a song's ISRC and the album's catalog number when the sheet has them.
- The cover is the audio file's, or, when it has none, the image in its folder (see [Covers from the folder](playlists-and-library.md#covers-from-the-folder)).
- A sheet that names a `.wav` file whose album was converted to `.flac` since still works: Openbar5000 looks for the same name with another audio extension.

A CUE song's tags can be changed in **Properties**: they're saved into the `.cue` file. The title, artist and composer are the song's; the album, album artist, date, genre, comment and disc are the whole album's, so changing them for one song changes them for all its songs. Everything else in the sheet stays as it was. The track number can't be changed (it's the song's place in the sheet), and neither can the artwork (it's the album file's). A sheet inside a `.flac` is shown but not changed.

A CUE song's lyrics are saved in a file of their own next to the sheet: song 3 of `Album.cue` gets `Album.03.lrc`. **Properties › Details** shows which audio file and sheet the song comes from.

## Next

- [Vinyl, lyrics and the equalizer](vinyl-lyrics-equalizer.md)
- [Performance and visualizations](performance.md)
