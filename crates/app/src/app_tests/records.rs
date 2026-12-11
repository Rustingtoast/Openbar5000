//! A song's record, styled in Properties: every control, kept by OK.

use super::*;
use slint::Model;

/// Properties, open on the only song.
fn open(app: &App) -> &ui::PropertiesWindow {
    app.window.invoke_row_properties_clicked(0);
    let properties = &app.handles.properties_window;
    assert!(properties.window().is_visible());
    properties
}

fn hex(color: slint::Color) -> String {
    crate::theme::color_to_hex(color)
}

/// An image of `width` by `height`, saved as a PNG at `path`.
fn picture(path: &Path, width: u32, height: u32) {
    image::RgbaImage::from_pixel(width, height, image::Rgba([200, 30, 30, 255])).save(path).unwrap();
}

#[test]
fn every_record_control_shows_at_once_and_ok_keeps_it() {
    let app = App::new();
    app.past_overlays();
    app.songs(&["a.wav"]);
    let properties = open(&app);
    let designs: Vec<String> = properties.get_vinyl_design_labels().iter().map(|l| l.to_string()).collect();
    assert_eq!(designs.len(), crate::vinyl_style::Design::ALL.len());

    // The vinyl's colour: typed, then picked from the swatches. A code that
    // isn't a colour changes nothing.
    properties.invoke_vinyl_hex_edited("#ff0000".into());
    assert_eq!(hex(properties.get_vinyl_color()), "#ff0000");
    assert!(properties.get_vinyl_color_changed());
    properties.invoke_vinyl_hex_edited("#zz".into());
    assert_eq!(hex(properties.get_vinyl_color()), "#ff0000");
    properties.invoke_vinyl_color_chosen("#00ff00".into());
    assert_eq!(hex(properties.get_vinyl_color()), "#00ff00");
    assert!(properties.get_dirty());
    properties.invoke_vinyl_color_reset();
    assert!(!properties.get_vinyl_color_changed());
    properties.invoke_vinyl_color_chosen("#00ff00".into());

    // The label: its own colour, back to the accent, matching the vinyl.
    properties.invoke_vinyl_label_hex_edited("#0000ff".into());
    assert_eq!(hex(properties.get_vinyl_label_color()), "#0000ff");
    properties.invoke_vinyl_label_color_chosen("#123456".into());
    assert_eq!(hex(properties.get_vinyl_label_color()), "#123456");
    assert!(properties.get_vinyl_label_custom());
    properties.invoke_vinyl_label_reset();
    assert_eq!(properties.get_vinyl_label_kind(), "accent");
    properties.invoke_vinyl_label_match_toggled(true);
    assert_eq!(properties.get_vinyl_label_kind(), "match");
    properties.invoke_vinyl_label_match_toggled(false);
    assert_eq!(properties.get_vinyl_label_kind(), "accent");
    properties.invoke_vinyl_label_art_toggled(false);
    assert!(!properties.get_vinyl_label_art());
    properties.invoke_vinyl_label_clear_toggled(true);
    assert!(properties.get_vinyl_label_clear());
    properties.invoke_vinyl_label_clarity_changed(0.3);
    assert!((properties.get_vinyl_label_clarity() - 0.3).abs() < 1e-6);

    // Each design but the own-image one (which asks for a file), and how
    // see-through a translucent record is.
    for (index, design) in crate::vinyl_style::Design::ALL.iter().enumerate() {
        if *design == crate::vinyl_style::Design::Texture {
            continue;
        }
        properties.invoke_vinyl_design_chosen(index as i32);
        assert_eq!(properties.get_vinyl_design(), design.id());
    }
    properties.invoke_vinyl_design_chosen(1);
    properties.invoke_vinyl_clarity_changed(0.8);
    assert!((properties.get_vinyl_clarity() - 0.8).abs() < 1e-6);
    // A design that isn't one: nothing.
    properties.invoke_vinyl_design_chosen(99);
    properties.invoke_vinyl_design_chosen(-1);
    assert_eq!(properties.get_vinyl_design(), "translucent");

    // Matching a see-through record, a clear label is as see-through.
    properties.invoke_vinyl_label_clear_toggled(false);
    properties.invoke_vinyl_label_match_toggled(true);
    properties.invoke_vinyl_label_clear_toggled(true);
    assert!((properties.get_vinyl_label_clarity() - 0.8).abs() < 1e-6, "{}", properties.get_vinyl_label_clarity());

    // Its own image: read (as the file dialog's choice would be), then
    // wrapped round it. One that isn't a picture says so; an answer for an
    // earlier request is let go.
    let image = app.dir.join("swirl.png");
    picture(&image, 64, 48);
    let name = crate::vinyl_style::import_texture(&image).unwrap();
    let request = app.handles.properties_editor.texture_request_now();
    properties.invoke_vinyl_texture_imported(request - 1, name.as_str().into(), "".into());
    assert_eq!(properties.get_vinyl_design(), "translucent", "a stale answer");
    properties.invoke_vinyl_texture_imported(request, "".into(), "That file isn't a picture".into());
    assert_eq!(properties.get_status(), "That file isn't a picture");
    properties.invoke_vinyl_texture_imported(request, name.as_str().into(), "".into());
    assert_eq!(properties.get_vinyl_design(), "texture");
    assert!(properties.get_vinyl_has_texture());
    assert_eq!(properties.get_status(), "");
    // Chosen again with an image already: no file dialog.
    properties.invoke_vinyl_design_chosen(0);
    let texture = crate::vinyl_style::Design::ALL.iter().position(|d| *d == crate::vinyl_style::Design::Texture).unwrap();
    properties.invoke_vinyl_design_chosen(texture as i32);
    assert_eq!(properties.get_vinyl_design(), "texture");

    // The colour picker, on the vinyl and on the label; closing Properties
    // by its title bar closes it too.
    properties.invoke_vinyl_pick_clicked();
    properties.invoke_vinyl_label_pick_clicked();
    properties.window().dispatch_event(slint::platform::WindowEvent::CloseRequested);
    app.tick(50);
    assert!(!properties.window().is_visible());

    // Opened again: nothing kept, it wasn't OK'd.
    let properties = open(&app);
    assert_eq!(properties.get_vinyl_design(), "classic");
    properties.invoke_vinyl_design_chosen(texture as i32 - 1);
    properties.invoke_vinyl_hex_edited("#336699".into());
    properties.invoke_vinyl_label_art_toggled(false);
    properties.invoke_ok_clicked();
    app.wait_for("the window to close", |app| !app.handles.properties_window.window().is_visible());
    let properties = open(&app);
    assert_eq!(properties.get_vinyl_design(), crate::vinyl_style::Design::ALL[texture - 1].id());
    assert_eq!(hex(properties.get_vinyl_color()), "#336699");
    assert!(!properties.get_vinyl_label_art());
}

#[test]
fn the_whole_album_or_just_the_song() {
    let app = App::new();
    app.past_overlays();
    app.songs(&["a.wav"]);
    let properties = open(&app);
    assert!(properties.get_vinyl_synced());
    // The song's own: changed, then back to the album's, which it shows.
    properties.invoke_vinyl_synced_toggled(false);
    properties.set_vinyl_synced(false);
    properties.invoke_vinyl_hex_edited("#aa0000".into());
    properties.invoke_vinyl_synced_toggled(true);
    properties.set_vinyl_synced(true);
    assert_eq!(hex(properties.get_vinyl_color()), hex(crate::vinyl_style::default_color()));
    // Back to its own: the colour it had before.
    properties.invoke_vinyl_synced_toggled(false);
    properties.set_vinyl_synced(false);
    properties.invoke_vinyl_hex_edited("#00aa00".into());
    properties.invoke_ok_clicked();
    app.wait_for("the window to close", |app| !app.handles.properties_window.window().is_visible());
    let properties = open(&app);
    assert_eq!(hex(properties.get_vinyl_color()), "#00aa00");
    assert!(!properties.get_vinyl_synced());
}

#[test]
fn a_cover_added_in_properties_is_written_into_the_song_and_can_be_taken_out() {
    let app = App::new();
    app.past_overlays();
    let song = app.songs(&["a.wav"]).remove(0);
    let properties = open(&app);
    let editor = &app.handles.properties_editor;
    let front = |properties: &ui::PropertiesWindow| properties.get_artwork().row_data(0).unwrap();
    assert!(!front(properties).present);
    // What isn't a picture, or isn't there, is said so and not taken.
    let notes = app.dir.join("notes.txt");
    std::fs::write(&notes, "not a picture").unwrap();
    editor.add_picture_file(0, &notes);
    assert!(properties.get_status().contains("isn\u{2019}t a picture"), "{}", properties.get_status());
    editor.add_picture_file(0, &app.dir.join("missing.png"));
    assert!(properties.get_status().contains("Couldn\u{2019}t read"), "{}", properties.get_status());
    // A kind that isn't one: nothing.
    editor.add_picture_file(99, &notes);
    assert!(!properties.get_dirty());
    // A real one: shown, not saved yet; OK writes it into the file.
    let cover = app.dir.join("cover.png");
    picture(&cover, 300, 300);
    editor.add_picture_file(0, &cover);
    assert!(front(properties).present);
    assert!(front(properties).info.contains("300\u{d7}300") || front(properties).info.contains("300x300"), "{}", front(properties).info);
    assert!(front(properties).info.contains("not saved yet"));
    assert!(properties.get_dirty());
    assert_eq!(properties.get_status(), "");
    let size = std::fs::metadata(&song).unwrap().len();
    properties.invoke_ok_clicked();
    app.wait_for("the window to close", |app| !app.handles.properties_window.window().is_visible());
    app.wait_for("the cover written", |_| std::fs::metadata(&song).unwrap().len() > size);
    assert!(engine::read_pictures(&song).iter().any(|p| p.kind == engine::PictureKind::Front));
    // Opened again: there, read from the file. Taken out, and gone from it.
    let properties = open(&app);
    app.wait_for("the cover shown", |app| app.handles.properties_window.get_artwork().row_data(0).unwrap().present);
    properties.invoke_artwork_remove(0);
    assert!(!front(properties).present);
    properties.invoke_artwork_remove(-3);
    properties.invoke_ok_clicked();
    app.wait_for("the cover taken out", |_| engine::read_pictures(&song).is_empty());
}

#[test]
fn the_details_tab_says_what_the_file_is_and_how_often_it_played() {
    let app = App::new();
    app.past_overlays();
    app.songs(&["a.wav"]);
    let details = |app: &App| -> Vec<(String, String)> {
        app.handles.properties_window.get_details().iter().map(|row| (row.label.to_string(), row.value.to_string())).collect()
    };
    open(&app);
    let shown = details(&app);
    let value = |shown: &[(String, String)], label: &str| {
        shown.iter().find(|(l, _)| l == label).unwrap_or_else(|| panic!("no {label}: {shown:?}")).1.clone()
    };
    assert_eq!(value(&shown, "Sample rate"), "8000 Hz");
    assert_eq!(value(&shown, "Channels"), "1");
    assert_eq!(value(&shown, "Encoding"), "lossless");
    assert_eq!(value(&shown, "Played"), "never");
    assert!(value(&shown, "Duration").contains("240000 samples"), "{shown:?}");
    app.handles.properties_window.invoke_cancel_clicked();
    // Played through once: counted.
    app.store.record_play(&app.dir.join("music").join("a.wav"), 1_700_000_000);
    open(&app);
    let shown = details(&app);
    assert_eq!(value(&shown, "Played"), "1 time");
    assert!(!value(&shown, "First played").is_empty());
}

#[test]
fn an_image_too_big_or_not_an_image_isnt_taken() {
    let app = App::new();
    let not_a_picture = app.dir.join("notes.png");
    std::fs::write(&not_a_picture, b"just text").unwrap();
    assert!(crate::vinyl_style::import_texture(&not_a_picture).unwrap_err().contains("JPEG or PNG"));
    assert!(crate::vinyl_style::import_texture(&app.dir.join("missing.png")).unwrap_err().contains("read"));
    // A big one is taken: its middle square, made small enough to draw.
    let big = app.dir.join("big.png");
    picture(&big, 3000, 2000);
    let name = crate::vinyl_style::import_texture(&big).unwrap();
    let kept = image::open(crate::vinyl_style::texture_dir().join(&name)).unwrap();
    assert_eq!(kept.width(), kept.height());
    assert!(kept.width() < 2000, "{}x{}", kept.width(), kept.height());
    // The same image twice: one file.
    assert_eq!(crate::vinyl_style::import_texture(&big).unwrap(), name);
}
