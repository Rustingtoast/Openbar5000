//! The plugin manager, on plugin folders made for each test.

use super::*;
use crate::store::Store;
use std::fs;

/// A plugin folder of its own, removed afterwards.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("openbar5000-mods-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    /// A plugin `id` with `manifest_rest` after its id/name/api lines, and
    /// `files` (name, contents) beside the manifest.
    fn plugin(&self, id: &str, manifest_rest: &str, files: &[(&str, &str)]) -> PathBuf {
        let dir = self.0.join(id);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(MANIFEST), format!("id = \"{id}\"\nname = \"Plugin {id}\"\napi = 1\n{manifest_rest}")).unwrap();
        for (name, text) in files {
            fs::write(dir.join(name), text).unwrap();
        }
        dir
    }

    fn manager(&self) -> Manager {
        let store = Rc::new(Store::open_in_memory().unwrap());
        Manager::new(store, vec![self.0.clone()], None)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const SAY_HI: &str = "openbar.on('start', function() openbar.notify('hi from ' .. openbar.plugin.id) end)";

fn notes(manager: &Manager) -> Vec<String> {
    manager
        .shared()
        .take_actions()
        .into_iter()
        .filter_map(|(_, action)| if let script::Action::Notify(text) = action { Some(text) } else { None })
        .collect()
}

#[test]
fn a_full_manifest_reads() {
    let manifest = parse_manifest(
        r#"
        id = "toast"
        name = " Toast "
        version = "1.2.0"
        author = "Me"
        description = "Hi"
        api = 1
        permissions = ["tracks", "menu"]
        script = "main.lua"
        themes = ["a.css", "themes/b.css"]
        library = "effect"
        "#,
    )
    .unwrap();
    assert_eq!(manifest.id, "toast");
    assert_eq!(manifest.name, "Toast");
    assert_eq!(manifest.permissions, Permissions { playback: false, tracks: true, menu: true, panels: false, playlist: false });
    assert_eq!(manifest.themes, ["a.css", "themes/b.css"]);
    assert_eq!(manifest.library.as_deref(), Some("effect"));
}

#[test]
fn bad_manifests_say_why() {
    let cases = [
        ("name = \"x\"\napi = 1", "id"),
        ("id = \"Bad Id\"\nname = \"x\"\napi = 1", "small letters"),
        ("id = \"x\"\nname = \"  \"\napi = 1", "name"),
        ("id = \"x\"\nname = \"x\"\napi = 99", "API 99"),
        ("id = \"x\"\nname = \"x\"\napi = 1\nscript = \"../../etc/passwd\"", "folder"),
        ("id = \"x\"\nname = \"x\"\napi = 1\nthemes = [\"/abs.css\"]", "folder"),
        ("id = \"x\"\nname = \"x\"\napi = 1\npermissions = [\"root\"]", "root"),
        ("id = \"x\"\nname = \"x\"\napi = 1\nscirpt = \"main.lua\"", "scirpt"),
        ("this is = = not toml", ""),
    ];
    for (text, says) in cases {
        let err = parse_manifest(text).expect_err(text);
        assert!(err.contains(says), "{text}: {err}");
    }
}

#[test]
fn discovery_lists_good_and_broken_plugins_once_each() {
    let first = Folder::new("discover-a");
    let second = Folder::new("discover-b");
    first.plugin("zeta", "", &[]);
    first.plugin("alpha", "", &[]);
    fs::create_dir_all(first.0.join("no-manifest")).unwrap();
    fs::create_dir_all(first.0.join(".hidden")).unwrap();
    fs::write(first.0.join("notes.txt"), "not a plugin").unwrap();
    // The same id again, in a later folder: the first one wins.
    second.plugin("alpha", "version = \"2\"", &[]);
    let found = discover(&[first.0.clone(), second.0.clone(), PathBuf::from("/nowhere/at/all")]);
    let ids: Vec<&str> = found.iter().map(|f| f.id.as_str()).collect();
    assert_eq!(ids, ["alpha", "no-manifest", "zeta"]);
    assert_eq!(found[0].dir, first.0.join("alpha"));
    assert!(found[1].manifest.as_ref().unwrap_err().contains("plugin.toml"));
}

#[test]
fn a_bare_library_is_a_plugin_with_an_effect() {
    let folder = Folder::new("bare");
    let file = format!("{}thing.{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_EXTENSION);
    fs::write(folder.0.join(&file), b"not really a library").unwrap();
    let found = discover(std::slice::from_ref(&folder.0));
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id, "thing");
    assert_eq!(found[0].manifest.as_ref().unwrap().library.as_deref(), Some(file.as_str()));
    // Native code: off until the user switches it on, saying why.
    let mut manager = folder.manager();
    manager.load();
    assert_eq!(manager.plugins[0].status(), Status::Off);
    assert!(!manager.rows()[0].enabled);
    assert!(manager.rows()[0].status.contains("native code"), "{}", manager.rows()[0].status);
    // Switched on, loading it fails, as it's no library: the plugin says
    // so, the rest carries on.
    manager.set_enabled("thing", true);
    manager.load();
    assert!(matches!(manager.plugins[0].status(), Status::Failed(_)));
    assert!(manager.rows()[0].failed && manager.rows()[0].native);
}

#[test]
fn the_users_order_comes_first() {
    let found = |ids: &[&str]| -> Vec<Found> {
        ids.iter().map(|id| Found { dir: PathBuf::new(), id: id.to_string(), manifest: Err(String::new()) }).collect()
    };
    let ordered = in_order(found(&["a", "b", "c", "d"]), &["c".into(), "gone".into(), "a".into()]);
    let ids: Vec<&str> = ordered.iter().map(|f| f.id.as_str()).collect();
    assert_eq!(ids, ["c", "a", "b", "d"]);
}

#[test]
fn scripts_load_start_and_hear_events_in_order() {
    let folder = Folder::new("events");
    folder.plugin("one", "script = \"main.lua\"", &[("main.lua", SAY_HI)]);
    folder.plugin("two", "script = \"main.lua\"", &[("main.lua", SAY_HI)]);
    let mut manager = folder.manager();
    manager.load();
    assert_eq!(notes(&manager), ["hi from one", "hi from two"]);
    assert!(manager.rows().iter().all(|r| r.status == "Running" && r.enabled));
    // Reordered, the second is first.
    manager.move_by("two", -1);
    manager.load();
    assert_eq!(notes(&manager), ["hi from two", "hi from one"]);
    // Moving past the ends stops there.
    manager.move_by("one", 50);
    manager.move_by("nobody", 1);
    manager.load();
    assert_eq!(notes(&manager), ["hi from two", "hi from one"]);
}

#[test]
fn a_plugin_away_for_a_while_keeps_its_place() {
    let folder = Folder::new("away");
    for id in ["a", "b", "c"] {
        folder.plugin(id, "script = \"main.lua\"", &[("main.lua", SAY_HI)]);
    }
    let mut manager = folder.manager();
    manager.load();
    let order = |manager: &Manager| manager.rows().iter().map(|r| r.id.clone()).collect::<Vec<_>>();
    manager.move_by("c", -2);
    manager.load();
    assert_eq!(order(&manager), ["c", "a", "b"]);
    // "a" away (its drive unplugged) while "b" is moved up past "c".
    let away = folder.0.join("a");
    fs::rename(&away, folder.0.join(".a-away")).unwrap();
    manager.load();
    manager.move_by("b", -1);
    // Back again.
    fs::rename(folder.0.join(".a-away"), &away).unwrap();
    manager.load();
    // "b" went before "c"; "a" kept its place after "c".
    assert_eq!(order(&manager), ["b", "c", "a"]);
}

#[test]
fn switched_off_plugins_stay_off_and_on_again() {
    let folder = Folder::new("enable");
    folder.plugin("one", "script = \"main.lua\"", &[("main.lua", SAY_HI)]);
    let mut manager = folder.manager();
    manager.set_enabled("one", false);
    manager.load();
    assert!(notes(&manager).is_empty());
    assert_eq!(manager.rows()[0].status, "Off");
    assert!(!manager.rows()[0].enabled);
    manager.set_enabled("one", true);
    manager.load();
    assert_eq!(notes(&manager), ["hi from one"]);
}

#[test]
fn a_broken_plugin_doesnt_stop_the_others() {
    let folder = Folder::new("broken");
    folder.plugin("bad-script", "script = \"main.lua\"", &[("main.lua", "error('boom')")]);
    folder.plugin("missing-script", "script = \"nope.lua\"", &[]);
    folder.plugin("missing-theme", "themes = [\"nope.css\"]", &[]);
    folder.plugin("missing-library", "library = \"nope\"", &[]);
    folder.plugin("good", "script = \"main.lua\"", &[("main.lua", SAY_HI)]);
    let mut manager = folder.manager();
    manager.set_enabled("missing-library", true);
    manager.load();
    assert_eq!(notes(&manager), ["hi from good"]);
    let rows = manager.rows();
    let status = |id: &str| rows.iter().find(|r| r.id == id).unwrap().status.clone();
    assert!(status("bad-script").contains("boom"));
    assert!(status("missing-script").contains("nope.lua"));
    assert!(status("missing-theme").contains("nope.css"));
    assert!(status("missing-library").contains("nope"));
    assert_eq!(status("good"), "Running");
}

#[test]
fn quit_is_heard_when_reloading_and_closing() {
    let folder = Folder::new("quit");
    folder.plugin("one", "script = \"main.lua\"", &[("main.lua", "openbar.on('quit', function() openbar.notify('bye') end)")]);
    let mut manager = folder.manager();
    manager.load();
    let shared = manager.shared().clone();
    manager.load();
    assert_eq!(notes(&manager), ["bye"]);
    drop(manager);
    assert_eq!(shared.take_actions().len(), 1);
}

#[test]
fn menu_items_and_timers_go_through_the_manager() {
    let folder = Folder::new("menu");
    folder.plugin(
        "one",
        "script = \"main.lua\"\npermissions = [\"menu\"]",
        &[("main.lua", "openbar.menu.add('First', function() openbar.notify('1') end) openbar.menu.add('Second', function() openbar.notify('2') end) openbar.after(5, function() openbar.notify('later') end)")],
    );
    folder.plugin("two", "script = \"main.lua\"\npermissions = [\"menu\"]", &[("main.lua", "openbar.menu.add('Third', function() openbar.notify('3') end)")]);
    let mut manager = folder.manager();
    manager.load();
    let menu = manager.menu();
    let titles: Vec<&str> = menu.iter().map(|m| m.title.as_str()).collect();
    assert_eq!(titles, ["First", "Second", "Third"]);
    manager.activate(&menu[2]);
    manager.activate(&menu[1]);
    manager.activate(&MenuEntry { plugin: 9, item: 0, title: String::new() });
    assert_eq!(notes(&manager), ["3", "2"]);
    manager.tick(4.0);
    assert!(notes(&manager).is_empty());
    manager.tick(5.0);
    assert_eq!(notes(&manager), ["later"]);
    // Off: its items go.
    manager.set_enabled("one", false);
    manager.load();
    assert_eq!(manager.menu().len(), 1);
}

#[test]
fn a_script_switched_off_for_errors_shows_as_failed() {
    let folder = Folder::new("errors");
    folder.plugin("noisy", "script = \"main.lua\"", &[("main.lua", "openbar.on('second', function() error('again') end)")]);
    let mut manager = folder.manager();
    manager.load();
    for second in 0..script::MAX_ERRORS {
        manager.emit("second", EventValue::Number(f64::from(second)));
    }
    let row = &manager.rows()[0];
    assert!(row.failed && row.status.contains("again"), "{}", row.status);
    // Then it hears nothing more, and has no menu.
    assert!(!manager.listens("second"));
}

#[test]
fn themes_come_from_running_plugins_only() {
    let folder = Folder::new("themes");
    folder.plugin("pack", "themes = [\"a.css\", \"b.css\"]", &[("a.css", ":root {}"), ("b.css", ":root {}")]);
    folder.plugin("off-pack", "themes = [\"c.css\"]", &[("c.css", ":root {}")]);
    let mut manager = folder.manager();
    manager.set_enabled("off-pack", false);
    manager.load();
    let themes = manager.themes();
    assert_eq!(themes.len(), 2);
    assert!(themes.iter().all(|(id, _)| id == "pack"));
    assert_eq!(manager.rows()[1].provides, "2 themes");
}

#[test]
fn rows_describe_each_plugin() {
    let folder = Folder::new("rows");
    folder.plugin(
        "full",
        "version = \"1.0\"\nauthor = \"Ana\"\ndescription = \"Does it all\"\npermissions = [\"playback\"]\nscript = \"main.lua\"\nthemes = [\"t.css\"]",
        &[("main.lua", "print('ready')"), ("t.css", "")],
    );
    let mut manager = folder.manager();
    manager.load();
    let row = &manager.rows()[0];
    assert_eq!(
        (row.version.as_str(), row.author.as_str(), row.description.as_str(), row.provides.as_str(), row.permissions.as_str()),
        ("1.0", "Ana", "Does it all", "script, a theme", "control playback")
    );
    assert_eq!(row.log, "ready");
    assert!(!row.native && !row.failed);
}

/// The example effect, built beside the test binary's folder: by
/// `cargo test --workspace`, or here (once) if not.
fn built_gain_dsp() -> Option<PathBuf> {
    built_example("gain-dsp", "gain_dsp")
}

/// The example native plugin `package` (its library `library`), built
/// beside the test binary's folder: by `cargo test --workspace`, or here
/// (once) if not.
fn built_example(package: &str, library: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let debug = exe.parent()?.parent()?;
    let name = format!("{}{library}.{}", std::env::consts::DLL_PREFIX, std::env::consts::DLL_EXTENSION);
    let find = || [debug.join(&name), debug.join("deps").join(&name)].into_iter().find(|p| p.is_file());
    if let Some(found) = find() {
        return Some(found);
    }
    // Into the same target folder, with the same settings.
    static BUILD: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one_at_a_time = BUILD.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(found) = find() {
        return Some(found);
    }
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let target = debug.parent()?;
    let built = std::process::Command::new(cargo)
        .args(["build", "-p", package, "--target-dir"])
        .arg(target)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .status()
        .is_ok_and(|status| status.success());
    if built { find() } else { None }
}

#[test]
fn a_native_effect_loads_and_runs_after_the_manager_is_gone() {
    // Never skipped quietly, which would look like a pass.
    let library = built_gain_dsp().expect("couldn't build the example effect (cargo build -p gain-dsp)");
    let folder = Folder::new("native");
    let dir = folder.plugin("gain", "library = \"gain_dsp\"", &[]);
    fs::copy(&library, dir.join(library.file_name().unwrap())).unwrap();
    let mut manager = folder.manager();
    manager.set_enabled("gain", true);
    manager.load();
    assert_eq!(manager.plugins[0].status(), Status::Running, "{:?}", manager.rows()[0].status);
    let mut effects = manager.take_effects();
    assert_eq!(effects.len(), 1);
    assert!(manager.take_effects().is_empty(), "taken once");
    assert!(manager.rows()[0].provides.contains("audio effect"));
    // The manager (and its copy of the library) gone, as on a reload: the
    // effect keeps the library loaded, so it still runs.
    drop(manager);
    let mut samples = vec![0.5f32; 64];
    effects[0].process(&mut samples, 2);
    assert!(samples.iter().all(|s| s.is_finite()));
    effects[0].reset();
    drop(effects);
}

#[test]
fn a_native_format_plays_its_files_while_its_plugin_runs() {
    let library = built_example("tone-decoder", "tone_decoder").expect("couldn't build the example format (cargo build -p tone-decoder)");
    let folder = Folder::new("format");
    let dir = folder.0.join("tone-decoder");
    fs::create_dir_all(&dir).unwrap();
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../plugins/tone-decoder/plugin.toml");
    fs::copy(&manifest, dir.join(MANIFEST)).unwrap();
    fs::copy(&library, dir.join(library.file_name().unwrap())).unwrap();
    let song = folder.0.join("beep.tone");
    fs::write(&song, "440 1.5").unwrap();

    let mut manager = folder.manager();
    manager.set_enabled("tone-decoder", true);
    manager.load();
    assert_eq!(manager.plugins[0].status(), Status::Running, "{:?}", manager.rows()[0].status);
    assert!(manager.rows()[0].provides.contains("plays .tone"), "{}", manager.rows()[0].provides);
    assert!(engine::is_audio_file(&song));
    assert_eq!(engine::load_metadata(&song).duration, std::time::Duration::from_millis(1500));
    // Decoded through the library, one decoder for each song.
    let mut decoder = engine::TrackDecoder::new();
    let info = engine::Decoder::open(&mut decoder, &song).unwrap();
    assert_eq!((info.sample_rate, info.channels), (8_000, 1));
    let mut samples = vec![0f32; 4000];
    assert_eq!(engine::Decoder::next_frame(&mut decoder, &mut samples).unwrap(), 4000);
    assert!(samples.iter().any(|s| s.abs() > 0.1) && samples.iter().all(|s| s.abs() <= 0.2));

    // Switched off: its files aren't songs any more; one open plays on.
    manager.set_enabled("tone-decoder", false);
    manager.load();
    assert!(!engine::is_audio_file(&song));
    assert_eq!(engine::Decoder::next_frame(&mut decoder, &mut samples).unwrap(), 4000);
    drop(manager);
    drop(decoder);
}

#[test]
fn formats_need_a_library_and_are_file_types() {
    let manifest = |rest: &str| parse_manifest(&format!("id = \"x\"\nname = \"x\"\napi = 1\n{rest}"));
    assert_eq!(manifest("library = \"x\"\nformats = [\".TONE\", \"wv\"]").unwrap().formats, ["tone", "wv"]);
    assert!(manifest("formats = [\"tone\"]").unwrap_err().contains("library"));
    assert!(manifest("library = \"x\"\nformats = [\"t one\"]").unwrap_err().contains("letters and digits"));
    assert!(manifest("library = \"x\"\nformats = [\"cue\"]").unwrap_err().contains("CUE"));
}

/// The example plugins shipped in `plugins/examples`, all loaded.
fn examples() -> Manager {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../plugins/examples");
    let mut manager = Manager::new(Rc::new(Store::open_in_memory().unwrap()), vec![dir], None);
    manager.load();
    manager
}

fn actions(manager: &Manager) -> Vec<script::Action> {
    manager.shared().take_actions().into_iter().map(|(_, a)| a).collect()
}

#[test]
fn every_example_plugin_loads_and_runs() {
    let manager = examples();
    let rows = manager.rows();
    let ids: Vec<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, ["listening-streak", "neon-themes", "now-playing-toast", "random-queue", "session-panel", "shelf-skin", "skip-intros"]);
    for row in &rows {
        assert_eq!(row.status, "Running", "{}: {}", row.id, row.status);
        assert!(!row.description.is_empty() && row.version == "1.0.0", "{}", row.id);
    }
    // Their themes are whole themes: every colour set.
    let base = crate::theme::ThemeRegistry::load(&Store::open_in_memory().unwrap()).entries[0].colors;
    let themes = manager.themes();
    assert_eq!(themes.len(), 2);
    for (_, path) in themes {
        let imported = crate::theme_css::from_css(&fs::read_to_string(&path).unwrap(), &base).unwrap();
        assert!(imported.missing.is_empty(), "{}: {:?}", path.display(), imported.missing);
        assert!(imported.name.is_some());
    }
}

#[test]
fn now_playing_toast_says_the_song() {
    let manager = examples();
    actions(&manager);
    let track = script::TrackInfo { title: "Song".into(), artist: "Ana".into(), ..Default::default() };
    manager.emit("track", EventValue::Track(Some(track)));
    assert_eq!(actions(&manager), [script::Action::Notify("\u{266b} Song \u{2014} Ana".into())]);
    // No track: nothing to say, and no error.
    manager.emit("track", EventValue::Track(None));
    assert!(actions(&manager).is_empty());
    assert!(manager.rows().iter().all(|r| !r.failed));
}

#[test]
fn skip_intros_remembers_where_a_song_starts() {
    let manager = examples();
    let entry = |title: &str| manager.menu().into_iter().find(|m| m.title == title).unwrap();
    let track = script::TrackInfo { title: "Long Intro".into(), path: "/music/a.flac".into(), ..Default::default() };
    // Nothing remembered: no seek.
    manager.emit("track", EventValue::Track(Some(track.clone())));
    assert!(!actions(&manager).iter().any(|a| matches!(a, script::Action::Seek(_))));
    {
        let mut state = manager.shared().state.borrow_mut();
        state.track = Some(track.clone());
        state.position = 31.7;
    }
    manager.activate(&entry("Skip intro from here"));
    actions(&manager);
    manager.emit("track", EventValue::Track(Some(track.clone())));
    assert!(actions(&manager).contains(&script::Action::Seek(31.0)));
    manager.activate(&entry("Forget this song's intro"));
    actions(&manager);
    manager.emit("track", EventValue::Track(Some(track)));
    assert!(!actions(&manager).iter().any(|a| matches!(a, script::Action::Seek(_))));
}

#[test]
fn listening_streak_counts_and_cheers_each_hour() {
    let manager = examples();
    let entry = manager.menu().into_iter().find(|m| m.title == "How long have I listened?").unwrap();
    for second in 0..3600 {
        manager.emit("second", EventValue::Number(f64::from(second)));
    }
    assert!(actions(&manager).contains(&script::Action::Notify("\u{1f389} 1 hours of music!".into())));
    manager.activate(&entry);
    assert_eq!(actions(&manager), [script::Action::Notify("1 h 00 min of music so far".into())]);
}

#[test]
fn panels_show_their_parts_and_run_their_buttons() {
    let folder = Folder::new("panels");
    folder.plugin(
        "panelled",
        "permissions = [\"panels\"]\nscript = \"main.lua\"",
        &[(
            "main.lua",
            r#"
            local clicks = 0
            local p = openbar.panel.add("counter", "Counter", { tab = "count" })
            local function show()
              p.set({
                { type = "heading", text = "Clicks" },
                { type = "text", text = tostring(clicks), style = "big" },
                { type = "progress", value = clicks / 4 },
                { type = "button", text = "More", on_click = function() clicks = clicks + 1; show() end },
                { type = "separator" },
              })
            end
            show()
            "#,
        )],
    );
    let mut manager = folder.manager();
    manager.load();
    let panels = manager.panels();
    assert_eq!(panels.len(), 1);
    let panel = &panels[0];
    assert_eq!(panel.kind.id(), "plugin:panelled/counter");
    assert_eq!(panel.kind.label(), "Counter");
    assert_eq!(panel.kind.tab_label(), "COU");
    let kinds: Vec<_> = panel.content.parts.iter().map(|p| p.kind.name()).collect();
    assert_eq!(kinds, ["heading", "text", "progress", "button", "separator"]);
    assert_eq!(panel.content.parts[1].style, "big");
    assert_eq!(panel.content.parts[3].action, Some(0));

    // Its button runs the script, which sets new parts: a change.
    let before = manager.panels_changed();
    manager.activate_panel(panel, 0);
    assert_ne!(manager.panels_changed(), before);
    let after = &manager.panels()[0].content.parts;
    assert_eq!(after[1].text, "1");
    assert_eq!(after[2].value, 0.25);
    // A button that isn't there does nothing.
    manager.activate_panel(panel, 9);
    assert!(manager.rows()[0].provides.contains("a panel"), "{}", manager.rows()[0].provides);
}

#[test]
fn panel_mistakes_are_errors_that_say_what_to_fix() {
    let shared = Rc::new(script::Shared::default());
    let allowed = Permissions { panels: true, ..Permissions::default() };
    let error = |source: &str, permissions: Permissions| {
        Script::load("t", "=t", source, permissions, shared.clone(), None).err().unwrap_or_default()
    };
    assert!(error("openbar.panel.add('a', 'A')", Permissions::default()).contains("panels"));
    assert!(error("openbar.panel.add('no spaces', 'A')", allowed).contains("id"));
    assert!(error("openbar.panel.add('a', '  ')", allowed).contains("title"));
    assert!(error("openbar.panel.add('a', 'A'); openbar.panel.add('a', 'B')", allowed).contains("already"));
    assert!(error("for i = 1, 5 do openbar.panel.add('p' .. i, 'P') end", allowed).contains("at most 4"));
    let set = |parts: &str| error(&format!("openbar.panel.add('a', 'A').set({parts})"), allowed);
    assert!(set("{ { type = 'video' } }").contains("no type"));
    assert!(set("{ 'text' }").contains("a table"));
    assert!(set("{ { type = 'text', style = 'huge' } }").contains("no style"));
    assert!(set("{ { type = 'button', text = 'Go' } }").contains("on_click"));
    // Fine: odd values are kept in range.
    let script = Script::load("t", "=t", "openbar.panel.add('a', 'A').set({ { type = 'progress', value = 7 }, { type = 'progress', value = 0/0 } })", allowed, shared.clone(), None).unwrap();
    let parts = &script.panels()[0].parts;
    assert_eq!((parts[0].value, parts[1].value), (1.0, 0.0));
}

#[test]
fn layouts_come_from_running_plugins_and_bad_ones_say_so() {
    let folder = Folder::new("layouts");
    let layout = crate::layout::Layout::built_in()[1].1.to_pretty_json();
    folder.plugin("shaped", "[[layouts]]\nname = \" Slim \"\nfile = \"slim.json\"", &[("slim.json", &layout)]);
    folder.plugin("broken", "[[layouts]]\nname = \"Bad\"\nfile = \"bad.json\"", &[("bad.json", "{ \"root\": 5 }")]);
    folder.plugin("absent", "[[layouts]]\nname = \"Gone\"\nfile = \"gone.json\"", &[]);
    let mut manager = folder.manager();
    manager.load();
    let layouts = manager.layouts();
    assert_eq!(layouts.len(), 1);
    assert_eq!((layouts[0].0.as_str(), layouts[0].1.as_str()), ("Plugin shaped", "Slim"));
    assert_eq!(layouts[0].2, crate::layout::Layout::built_in()[1].1);
    let rows = manager.rows();
    let row = |id: &str| rows.iter().find(|r| r.id == id).unwrap().clone();
    assert!(row("shaped").provides.contains("a layout"));
    assert!(row("broken").failed && row("broken").status.contains("isn't a layout"), "{}", row("broken").status);
    assert!(row("absent").failed && row("absent").status.contains("couldn't read"), "{}", row("absent").status);
    assert!(parse_manifest("id = \"x\"\nname = \"X\"\napi = 1\n[[layouts]]\nname = \"\"\nfile = \"a.json\"").unwrap_err().contains("no name"));
    assert!(parse_manifest("id = \"x\"\nname = \"X\"\napi = 1\n[[layouts]]\nname = \"A\"\nfile = \"../a.json\"").is_err());
    let twice = |table: &str| format!("id = \"x\"\nname = \"X\"\napi = 1\n[[{table}]]\nname = \"Night\"\nfile = \"a\"\n[[{table}]]\nname = \" Night \"\nfile = \"b\"");
    assert_eq!(parse_manifest(&twice("skins")).unwrap_err(), "two skins are called \"Night\"");
    assert_eq!(parse_manifest(&twice("layouts")).unwrap_err(), "two layouts are called \"Night\"");
}

#[test]
fn the_random_queue_example_queues_a_song_of_the_playlist() {
    let manager = examples();
    let random = manager.plugins.iter().find(|p| p.found.id == "random-queue").unwrap();
    assert_eq!(random.status(), Status::Running);
    *manager.shared().playlist.borrow_mut() = Some(Box::new(|| {
        ["One", "Two", "Three"].iter().map(|t| script::TrackInfo { title: t.to_string(), ..Default::default() }).collect()
    }));
    actions(&manager);
    let menu = manager.menu();
    let queue = menu.iter().find(|m| m.title == "Queue a Random Song").unwrap();
    manager.activate(queue);
    let done = actions(&manager);
    assert!(matches!(done.as_slice(), [script::Action::Song { index, action: engine::SongAction::Enqueue, .. }, script::Action::Notify(_)] if *index < 3), "{done:?}");
    // An empty playlist: said, nothing queued.
    *manager.shared().playlist.borrow_mut() = Some(Box::new(Vec::new));
    let next = menu.iter().find(|m| m.title == "Play a Random Song Next").unwrap();
    manager.activate(next);
    assert_eq!(actions(&manager), [script::Action::Notify("The playlist is empty".into())]);
}
