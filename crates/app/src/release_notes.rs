//! What's new in this release, shown once after updating to it (and after
//! the welcome on a first start). Only this release's: each release replaces
//! these with its own.

/// The version these notes are for: this build's.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// (feature, a line or two about it).
pub const NOTES: &[(&str, &str)] = &[
    (
        "Plugins",
        "Scripts, themes and audio effects from anyone: the new Plugins menu, managed in Preferences \u{203a} Plugins. Switch them on and off and order them without restarting. Help \u{203a} Documentation \u{203a} Writing plugins shows how to make one.",
    ),
    (
        "A new year in review",
        "Your year in music, all new and story-style: minutes counting up, your first song, an artist race, your listening clock and a summary card. From 1 December, and every past year any time in View \u{203a} Year in Review.",
    ),
    (
        "Documentation, built in",
        "Help \u{203a} Documentation: the whole guide inside the app, searchable. The tour and what's new are in the View menu again too.",
    ),
    (
        "Your choice of performance",
        "Preferences \u{203a} Visualizations: turn off dynamic performance adjustment to keep your frame rates, or hide the waveform and spectrum altogether.",
    ),
    (
        "Themes made easier",
        "Download Example CSS saves a theme file with every colour explained, ready to edit and import.",
    ),
    (
        "Little things",
        "The welcome tour no longer closes on a stray click beside it.",
    ),
];
