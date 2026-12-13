//! `cargo run --bin demo`: Openbar5000 on a made-up library, with two
//! years of listening behind it and the holiday logos a click away (see
//! the app's `demo` module). Nothing of your own is read or changed.

// As `openbar5000`: a window, not a console program, on Windows.
#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() {
    app::run(app::Start::Demo);
}
