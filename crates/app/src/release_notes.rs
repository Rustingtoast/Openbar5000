//! What's new in this release, shown once after updating to it (and after
//! the welcome on a first start). Only this release's: each release replaces
//! these with its own.

/// The version these notes are for: this build's.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// One feature, a tab of its own in What's New.
pub struct Note {
    pub title: &'static str,
    /// A line or two about it.
    pub text: &'static str,
    /// Its picture: a name `WhatsNewOverlay` knows (`overlays.slint`,
    /// `picture`), or "" for none.
    pub picture: &'static str,
}

pub const NOTES: &[Note] = &[
    Note {
        title: "Up next: the queue",
        text: "Right-click a song and choose Play Next or Add to Queue: it plays before the playlist goes on. The queue button by the progress bar shows what's coming; drag songs to reorder them.",
        picture: "queue",
    },
    Note {
        title: "The focus view",
        text: "A big, quiet view of the song playing: its cover, its record or its lyrics, large controls and the queue beside them. Open it with the button next to the queue's, or View \u{203a} Focus View.",
        picture: "focus",
    },
    Note {
        title: "Four looks for lyrics",
        text: "Scroll, Prompter, Big LCD and the new Segment display, lit like a car stereo. Choose one in Preferences \u{203a} Lyrics, or with the settings button on the lyrics panel.",
        picture: "lyrics",
    },
    Note {
        title: "Layouts, and plugin panels",
        text: "View \u{203a} Layouts has whole layouts to choose from: Standard, Compact, Big Cover and any your plugins bring. Your own is kept as My Layout. Plugins can now add panels of their own, placed like any other.",
        picture: "layouts",
    },
    Note {
        title: "Skins: a whole new window",
        text: "Plugins can now replace the whole window with a design of their own, like Shelf, the example skin. Choose one in Preferences \u{203a} Appearance or View \u{203a} Skin. The menu bar stays, and Ctrl+Shift+K always brings the classic window back. Help \u{203a} Documentation \u{203a} Making skins shows how to make one.",
        picture: "skins",
    },
    Note {
        title: "Plugins",
        text: "Scripts, themes, layouts, skins and audio effects from anyone: the Plugins menu, managed in Preferences \u{203a} Plugins. Audio effects start switched off: switch each on once there. Help \u{203a} Documentation \u{203a} Writing plugins shows how to make one.",
        picture: "plugins",
    },
    Note {
        title: "A new year in review",
        text: "Your year in music, all new and story-style: minutes counting up, your first song, an artist race, your listening clock and a summary card. From 1 December, and every past year any time in View \u{203a} Year in Review.",
        picture: "year-review",
    },
    Note {
        title: "Even loudness",
        text: "Songs now play at about the same loudness, so you don't reach for the volume between an old record and a new single. Openbar5000 uses a song's ReplayGain tags, or measures it once in the background. Per song or per album, or off, in Preferences \u{203a} Output.",
        picture: "",
    },
    Note {
        title: "Crossfade",
        text: "The next song now fades in as the one playing fades out, over 5 seconds. Make it 1 to 12 seconds, or turn it off, in Preferences \u{203a} Output. Songs of the same album run straight on unless you choose otherwise.",
        picture: "",
    },
    Note {
        title: "CUE sheets",
        text: "Albums ripped as one big file with a .cue sheet now play as their songs: each with its own title, length, waveform and loudness, one after the other with no gap. Open the .cue file, or add its folder. A FLAC with its sheet inside works too, and a song's tags can be changed in Properties: they're saved into the sheet.",
        picture: "",
    },
    Note {
        title: "Global hotkeys",
        text: "Preferences \u{203a} Integrations \u{203a} Global hotkeys: play, pause, skip, seek and change the volume from any program, a game included. Click a field and press the keys.",
        picture: "",
    },
    Note {
        title: "Rename files by their tags",
        text: "Select songs, right-click \u{203a} Rename by Tags: a pattern like %tracknumber% - %title% names the files, with a preview. Playlists, play counts and history follow them.",
        picture: "",
    },
    Note {
        title: "Convert to FLAC or WAV",
        text: "Select songs, right-click \u{203a} Convert: they're written anew into a folder you choose, lossless, with their tags and cover. A CUE album comes out as one file per song.",
        picture: "",
    },
    Note {
        title: "Write ReplayGain tags",
        text: "Select songs, right-click \u{203a} ReplayGain: their loudness is measured and written into the files, per song or as albums, for any player to use. CUE albums get it in their sheet.",
        picture: "",
    },
    Note {
        title: "Auto-playlists",
        text: "File \u{203a} New Auto-Playlist makes a playlist that's a search of your library, kept up to date: the most played, songs not heard for a year, jazz from the sixties. Change its search in the Playlist Manager.",
        picture: "",
    },
    Note {
        title: "Opus, AIFF and more",
        text: "Opus (.opus), AIFF (.aiff), CAF (.caf), MP2 and Matroska/WebM audio files now play, and show their length and format in the playlist. A song is no longer cut short when the next one has another sample rate.",
        picture: "",
    },
    Note {
        title: "Stop after current, shuffle by album",
        text: "Playback \u{203a} Stop After Current stops when the song playing ends (right-click a song for it too). Playback \u{203a} Shuffle by Album makes Shuffle play whole albums, each from start to finish, in a random order.",
        picture: "",
    },
    Note {
        title: "Covers and lyrics from files",
        text: "A song without a cover of its own shows the cover.jpg or folder.jpg in its folder, and one without lyrics shows the .lrc file next to it. A CUE song's lyrics are saved in an .lrc file of their own.",
        picture: "",
    },
    Note {
        title: "Last.fm",
        text: "Add what you play to your Last.fm profile: connect in Preferences \u{203a} Integrations, allow Openbar5000 in your browser, and every song you listen to is scrobbled. Plays made offline are sent later, and Openbar5000's own statistics keep counting as before.",
        picture: "",
    },
    Note {
        title: "Playlist files",
        text: "Bring playlists from other players, and take yours to them: File \u{203a} Import Playlist and Export Playlist read and save M3U and PLS files, the kind nearly every player, phone and car stereo knows.",
        picture: "",
    },
    Note {
        title: "Documentation, built in",
        text: "Help \u{203a} Documentation: the whole guide inside the app, searchable. The tour and what's new are in the View menu again too.",
        picture: "docs",
    },
    Note {
        title: "Little things",
        text: "The last song of a playlist now plays to its very end.\n\nPreferences \u{203a} Visualizations: turn off dynamic performance adjustment to keep your frame rates, or hide the waveform and spectrum altogether.\n\nDownload Example CSS saves a theme file with every colour explained, ready to edit and import.\n\nNotices like \u{201c}Queued\u{201d} leave the status bar after a moment, and the welcome tour no longer closes on a stray click beside it.\n\nDrop-down choices in Preferences follow changes made elsewhere: the equalizer's preset shows Custom as soon as you move a band.",
        picture: "",
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    /// Every picture named is one the overlay has.
    #[test]
    fn every_picture_is_in_the_overlay() {
        let overlay = include_str!("../../ui/ui/overlays.slint");
        for note in NOTES.iter().filter(|n| !n.picture.is_empty()) {
            let line = format!("name == \"{}\" ? @image-url(\"assets/whats-new/{}.jpg\")", note.picture, note.picture);
            assert!(overlay.contains(&line), "{}: no picture {:?} in overlays.slint", note.title, note.picture);
        }
    }
}
