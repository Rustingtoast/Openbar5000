//! What's new in this release, shown once after updating to it (and after
//! the welcome on a first start). Only this release's: each release replaces
//! these with its own.

/// The version these notes are for: this build's.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// One feature, a tab of its own in What's New: what it is in a sentence,
/// what it does a line each, and where to find it.
pub struct Note {
    pub title: &'static str,
    /// What it is, in a sentence.
    pub summary: &'static str,
    /// What it does, a short line each.
    pub points: &'static [&'static str],
    /// Where to find it ("Preferences \u{203a} Output"), or "".
    pub find: &'static str,
    /// Its picture: a name `WhatsNewOverlay` knows (`overlays.slint`,
    /// `picture`), or "" for none.
    pub picture: &'static str,
}

pub const NOTES: &[Note] = &[
    Note {
        title: "Up next: the queue",
        summary: "Songs you pick play before the playlist goes on.",
        points: &[
            "Right-click a song \u{203a} Play Next or Add to Queue.",
            "The queue button by the progress bar shows what's coming.",
            "Drag songs in the queue to reorder them.",
        ],
        find: "Right-click a song",
        picture: "queue",
    },
    Note {
        title: "The focus view",
        summary: "A big, quiet view of the song playing.",
        points: &["Its cover, its record or its lyrics, large.", "Big controls, and the queue beside them."],
        find: "View \u{203a} Focus View, or the button next to the queue's",
        picture: "focus",
    },
    Note {
        title: "Four looks for lyrics",
        summary: "Lyrics can scroll, play like a prompter, or light up a display.",
        points: &["Scroll, Prompter, Big LCD, and the new Segment display, lit like a car stereo."],
        find: "Preferences \u{203a} Lyrics, or the settings button on the lyrics panel",
        picture: "lyrics",
    },
    Note {
        title: "Layouts, and plugin panels",
        summary: "Whole layouts to choose from, and panels from plugins.",
        points: &[
            "Standard, Compact, Big Cover, and any your plugins bring.",
            "Your own arrangement is kept as My Layout.",
            "Plugins can add panels of their own, placed like any other.",
        ],
        find: "View \u{203a} Layouts",
        picture: "layouts",
    },
    Note {
        title: "Skins: a whole new window",
        summary: "Plugins can replace the whole window with a design of their own.",
        points: &[
            "Try Shelf, the example skin.",
            "The menu bar stays, and Ctrl+Shift+K always brings the classic window back.",
            "Help \u{203a} Documentation \u{203a} Making skins shows how to make one.",
        ],
        find: "Preferences \u{203a} Appearance, or View \u{203a} Skin",
        picture: "skins",
    },
    Note {
        title: "Plugins",
        summary: "Scripts, themes, layouts, skins, audio effects and file formats, from anyone.",
        points: &[
            "Scripts can play, queue and remove songs, and clear the queue.",
            "Plugins can add file types the player doesn't know.",
            "Plugins with native code start switched off: switch each on once.",
            "Help \u{203a} Documentation \u{203a} Writing plugins shows how to make one.",
        ],
        find: "The Plugins menu; manage them in Preferences \u{203a} Plugins",
        picture: "plugins",
    },
    Note {
        title: "A new year in review",
        summary: "Your year in music, all new and story-style.",
        points: &[
            "Minutes counting up, your first song, an artist race and your listening clock.",
            "A summary card to finish.",
            "Shown from 1 December; every past year any time.",
        ],
        find: "View \u{203a} Year in Review",
        picture: "year-review",
    },
    Note {
        title: "Even loudness",
        summary: "Songs play at about the same loudness, so you don't reach for the volume.",
        points: &["Uses a song's ReplayGain tags, or measures it once in the background.", "Per song, per album, or off."],
        find: "Preferences \u{203a} Output",
        picture: "",
    },
    Note {
        title: "Crossfade",
        summary: "The next song fades in as the one playing fades out.",
        points: &[
            "5 seconds to start with; make it 1 to 12, or turn it off.",
            "Songs of the same album run straight on, unless you choose otherwise.",
        ],
        find: "Preferences \u{203a} Output",
        picture: "",
    },
    Note {
        title: "CUE sheets",
        summary: "Albums ripped as one big file with a .cue sheet play as their songs.",
        points: &[
            "Each song with its own title, length, waveform and loudness, with no gap between.",
            "Open the .cue file, or add its folder.",
            "A FLAC with its sheet inside works too.",
            "Change a song's tags in Properties: they're saved into the sheet.",
        ],
        find: "File \u{203a} Open, or the media library",
        picture: "",
    },
    Note {
        title: "Global hotkeys",
        summary: "Control the player from any program, a game included.",
        points: &["Play, pause, skip, seek, change the volume, show the window.", "Click a field and press the keys."],
        find: "Preferences \u{203a} Integrations \u{203a} Global hotkeys",
        picture: "",
    },
    Note {
        title: "Rename files by their tags",
        summary: "Name your files from their tags, with a pattern.",
        points: &[
            "A pattern like %tracknumber% - %title%, with a preview before anything changes.",
            "Playlists, play counts and history follow the files.",
        ],
        find: "Select songs, right-click \u{203a} Rename by Tags",
        picture: "",
    },
    Note {
        title: "Convert to FLAC or WAV",
        summary: "Write songs anew into a folder you choose, lossless.",
        points: &["Tags and cover come along.", "A CUE album comes out as one file per song."],
        find: "Select songs, right-click \u{203a} Convert",
        picture: "",
    },
    Note {
        title: "Write ReplayGain tags",
        summary: "Measure songs' loudness and write it into the files, for any player to use.",
        points: &["Per song, or as albums.", "CUE albums get it in their sheet."],
        find: "Select songs, right-click \u{203a} ReplayGain",
        picture: "",
    },
    Note {
        title: "Auto-playlists",
        summary: "A playlist that's a search of your library, kept up to date.",
        points: &["The most played, songs not heard for a year, jazz from the sixties.", "Change its search in the Playlist Manager."],
        find: "File \u{203a} New Auto-Playlist",
        picture: "",
    },
    Note {
        title: "Opus, AIFF and more",
        summary: "More kinds of files play, with their length and format shown.",
        points: &[
            "Opus (.opus), AIFF (.aiff), CAF (.caf), MP2, and Matroska/WebM audio.",
            "A song is no longer cut short when the next one has another sample rate.",
        ],
        find: "",
        picture: "",
    },
    Note {
        title: "Stop after current, shuffle by album",
        summary: "Two new ways to play.",
        points: &[
            "Stop After Current stops when the song playing ends; right-click a song for it too.",
            "Shuffle by Album plays whole albums, each from start to finish, in a random order.",
        ],
        find: "The Playback menu",
        picture: "",
    },
    Note {
        title: "Covers and lyrics from files",
        summary: "Songs without their own cover or lyrics use the files beside them.",
        points: &[
            "A cover.jpg or folder.jpg in the song's folder.",
            "An .lrc file next to the song.",
            "A CUE song's lyrics are saved in an .lrc file of their own.",
        ],
        find: "",
        picture: "",
    },
    Note {
        title: "Last.fm",
        summary: "Add what you play to your Last.fm profile.",
        points: &[
            "Connect, then allow Openbar5000 in your browser: every song you listen to is scrobbled.",
            "Plays made offline are sent later.",
            "Openbar5000's own statistics keep counting as before.",
        ],
        find: "Preferences \u{203a} Integrations",
        picture: "",
    },
    Note {
        title: "Playlist files",
        summary: "Bring playlists from other players, and take yours to them.",
        points: &["M3U and PLS files, the kind nearly every player, phone and car stereo knows."],
        find: "File \u{203a} Import Playlist and Export Playlist",
        picture: "",
    },
    Note {
        title: "Documentation, built in",
        summary: "The whole guide inside the app, searchable.",
        points: &["The tour and what's new are in the View menu again too."],
        find: "Help \u{203a} Documentation",
        picture: "docs",
    },
    Note {
        title: "Little things",
        summary: "Smaller changes that add up.",
        points: &[
            "The last song of a playlist now plays to its very end.",
            "Preferences \u{203a} Visualizations: keep your frame rates by turning off dynamic performance adjustment, or hide the waveform and spectrum.",
            "Download Example CSS saves a theme file with every colour explained, ready to edit and import.",
            "Notices like \u{201c}Queued\u{201d} leave the status bar after a moment.",
            "The welcome tour no longer closes on a stray click beside it.",
            "Drop-down choices in Preferences follow changes made elsewhere.",
        ],
        find: "",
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

    /// Each note says what it is, and its points are short lines, not
    /// paragraphs.
    #[test]
    fn every_note_is_a_summary_and_short_points() {
        for note in NOTES {
            assert!(!note.summary.is_empty(), "{}: no summary", note.title);
            for point in note.points {
                assert!(!point.contains('\n') && point.chars().count() <= 160, "{}: {point:?} is too long for a point", note.title);
            }
        }
    }
}
