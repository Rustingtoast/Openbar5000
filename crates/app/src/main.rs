//! `openbar5000`: the app (see the `app` library for all of it).

// A window, not a console program, on Windows: otherwise starting it from
// the Start menu or a shortcut opens a terminal next to it for the log. Its
// log still shows when it's started from one (see `attach_parent_console`).
#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    app::run(app::Start::Normal);
}
