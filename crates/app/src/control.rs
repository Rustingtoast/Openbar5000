//! Remote control for testing: drive the running app from outside.
//!
//! Off unless the app is started with `OPENBAR5000_CONTROL` set: to a port
//! number, or to anything else for [`DEFAULT_PORT`]. Then it listens on
//! `127.0.0.1` (this computer only) for one JSON request per line --
//!
//! ```json
//! {"cmd": "status"}
//! {"cmd": "seek", "seconds": 30}
//! {"cmd": "screenshot", "window": "settings", "path": "/tmp/s.png"}
//! ```
//!
//! -- and answers each with one line: `{"ok": true, "result": ...}` or
//! `{"ok": false, "error": "..."}`. The commands are listed in
//! [`COMMANDS`]. `openbar5000-mcp` (`crates/mcp`) offers them to AI agents
//! as MCP tools, and launches the app with this switched on.
//!
//! Requests are carried out on the UI thread, between frames, through the
//! windows' own callbacks: what's tested is what a user would get.
//!
//! # Safety
//!
//! Only this computer can connect, and with `OPENBAR5000_CONTROL_TOKEN` set
//! (`openbar5000-mcp` sets a random one) every request must carry it as
//! `"token"`, so other programs and users here can't drive the app. A
//! client that sends anything but JSON -- a web page's HTTP request, say --
//! is hung up on at once, before any of it is carried out; so is a line
//! over [`MAX_LINE`]. At most [`MAX_CLIENTS`] are served at a time. Every
//! number is checked and kept to sensible bounds, and slow work (searching
//! a folder) is done off the UI thread, so no request can crash or freeze
//! the app.

use crate::wiring::UiHandles;
use serde_json::{json, Value};
use slint::platform::{PointerEventButton, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, Model};
use std::cell::RefCell;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::time::Duration;

/// The port when `OPENBAR5000_CONTROL` isn't a number.
pub const DEFAULT_PORT: u16 = 47_500;

/// The longest request line, in bytes.
pub const MAX_LINE: usize = 1 << 20;

/// The most clients served at once; more are turned away.
pub const MAX_CLIENTS: usize = 8;

/// Clients being served.
static CLIENTS: AtomicUsize = AtomicUsize::new(0);

/// Every command, and what it takes.
pub const COMMANDS: &[(&str, &str)] = &[
    ("status", "what's playing, the position, volume, overlay, toast and window size"),
    ("playlist", "the playlist's tracks"),
    ("play / pause / toggle / stop / next / previous", "playback"),
    ("seek", "seconds"),
    ("volume", "value: 0 to 1"),
    ("open", "paths: files or folders, added to the playlist"),
    ("play_index", "index: a playlist row"),
    ("show", "what: settings (tab), statistics, docs, welcome, whats-new, year-review (year), plugins, about, playlists (the Playlist Manager), sleep-timer"),
    ("close", "window: settings, statistics, docs, about, playlists -- or overlay, for the main window's"),
    ("screenshot", "window: main (default), settings, statistics, docs, about, playlists; path: where to save the PNG; region {x, y, width, height} in logical pixels; zoom: 1 to 8"),
    ("click", "window, x, y: logical pixels; button: left (default), right (opens context menus) or middle"),
    ("hover", "window, x, y: moves the pointer there, for hover effects and tooltips"),
    ("scroll", "window, x, y, dy (and dx): logical pixels; negative dy scrolls down"),
    ("key", "window, text: typed into the focused item (\"\\n\" is Return, \"\\u{1b}\" Escape)"),
    ("resize", "width, height: the main window"),
    ("themes", "the themes, and which is chosen"),
    ("theme", "id: choose a theme"),
    ("plugins", "the plugins and their state"),
    ("plugins_reload", "reload every plugin"),
    ("plugin_enable", "id, on"),
    ("plugin_move", "id, by"),
    ("plugin_menu", "index: run a Plugins menu item (see status)"),
    ("drag", "window, from {x, y}, to {x, y}, steps: presses at from, moves to to in steps, releases (release: false keeps the button down, to look mid-drag)"),
    ("release", "window, x, y: lets go of the button a drag kept down"),
    ("queue", "what plays next: the queued tracks and where the playlist goes on (indices and titles)"),
    ("queue_action", "action: add / play_next (index: playlist row), move (from, to), remove / play_queued (position), play_upcoming (position), clear"),
    ("skin", "the skins plugins bring, the one chosen and showing, and why not if not; choose: a skin's id, or \"\" for the classic window"),
    ("layout", "the layouts View > Layouts offers and the panels placed (kind, label, where); choose: a layout's title, or \"mine\" for My Layout"),
    ("view", "focus: open or close the focus view, tab: album / vinyl / lyrics / queue, queue: open or close the queue sheet"),
    ("commands", "this list"),
    ("quit", "close the app"),
];

thread_local! {
    /// The app, for requests (UI thread only).
    static APP: RefCell<Option<Rc<UiHandles>>> = const { RefCell::new(None) };
}

/// The port to listen on, if switched on.
pub fn port_wanted() -> Option<u16> {
    let value = std::env::var("OPENBAR5000_CONTROL").ok()?;
    Some(value.trim().parse().unwrap_or(DEFAULT_PORT))
}

/// The token requests must carry, if one is set.
fn token_wanted() -> Option<String> {
    std::env::var("OPENBAR5000_CONTROL_TOKEN").ok().filter(|t| !t.is_empty())
}

/// Starts listening, if switched on (see the module's comment). Call on the
/// UI thread, before the event loop runs; [`stop`] once it has ended.
pub fn start(handles: Rc<UiHandles>) {
    if let Some(port) = port_wanted() {
        listen(handles, port, token_wanted());
    }
}

/// Listens on `port` (0: any free one) for requests carrying `token`, if
/// one is given; the port it listens on, if it could.
fn listen(handles: Rc<UiHandles>, port: u16, token: Option<String>) -> Option<u16> {
    let listener = match TcpListener::bind(("127.0.0.1", port)) {
        Ok(listener) => listener,
        Err(e) => {
            tracing::warn!("remote control: couldn't listen on port {port}: {e}");
            return None;
        }
    };
    let port = listener.local_addr().map_or(port, |address| address.port());
    APP.with(|app| *app.borrow_mut() = Some(handles));
    tracing::info!("remote control: listening on 127.0.0.1:{port}");
    let spawned = std::thread::Builder::new().name("remote-control".into()).spawn(move || {
        for stream in listener.incoming().flatten() {
            if CLIENTS.fetch_add(1, Ordering::SeqCst) >= MAX_CLIENTS {
                CLIENTS.fetch_sub(1, Ordering::SeqCst);
                let mut stream = stream;
                let _ = writeln!(stream, "{}", json!({"ok": false, "error": "too many clients"}));
                continue;
            }
            let token = token.clone();
            let spawned = std::thread::Builder::new().name("remote-control-client".into()).spawn(move || {
                serve(stream, token.as_deref(), on_ui_thread);
                CLIENTS.fetch_sub(1, Ordering::SeqCst);
            });
            if spawned.is_err() {
                CLIENTS.fetch_sub(1, Ordering::SeqCst);
            }
        }
    });
    match spawned {
        Ok(_) => Some(port),
        Err(e) => {
            tracing::warn!("remote control: couldn't start: {e}");
            None
        }
    }
}

/// Lets the app go: call once the event loop has ended, so its windows
/// are let go of then, not as the program exits.
pub fn stop() {
    APP.with(|app| app.borrow_mut().take());
}

/// What to do with a request line.
#[derive(Debug, PartialEq)]
enum Line {
    /// Carry this out.
    Request(Value),
    /// Answer with this error, and go on.
    Refuse(&'static str),
    /// Not a client of ours (not JSON): hang up, doing nothing.
    HangUp,
}

/// Checks a request line: JSON (an object), with the token if one is set.
fn check(line: &str, token: Option<&str>) -> Line {
    let Ok(request) = serde_json::from_str::<Value>(line) else { return Line::HangUp };
    if !request.is_object() {
        return Line::HangUp;
    }
    match token {
        Some(token) if request.get("token").and_then(Value::as_str) != Some(token) => Line::Refuse("wrong or missing token"),
        _ => Line::Request(request),
    }
}

/// Reads one line of at most [`MAX_LINE`] bytes (without its newline):
/// `None` at the end, or for a longer line, or one that isn't UTF-8.
fn read_line(reader: &mut impl BufRead) -> Option<String> {
    let mut bytes = Vec::new();
    let read = std::io::Read::take(&mut *reader, MAX_LINE as u64 + 1).read_until(b'\n', &mut bytes).ok()?;
    if read == 0 || (bytes.len() > MAX_LINE && !bytes.ends_with(b"\n")) {
        return None;
    }
    let line = String::from_utf8(bytes).ok()?;
    Some(line.trim_end_matches(['\r', '\n']).to_string())
}

/// Answers one client's requests, one line each, until it hangs up (or is
/// hung up on: see [`check`]). `run` carries a request out.
fn serve(stream: TcpStream, token: Option<&str>, run: impl Fn(Value) -> Value) {
    let Ok(mut writer) = stream.try_clone() else { return };
    let mut reader = BufReader::new(stream);
    while let Some(line) = read_line(&mut reader) {
        if line.trim().is_empty() {
            continue;
        }
        let answer = match check(&line, token) {
            Line::Request(request) => run(request),
            Line::Refuse(error) => json!({"ok": false, "error": error}),
            Line::HangUp => return,
        };
        if writeln!(writer, "{answer}").is_err() {
            return;
        }
    }
}

/// `open`'s paths, folders searched for songs: done here, on the client's
/// thread, since a big folder takes a while.
fn expand_paths(request: &Value) -> Result<Vec<std::path::PathBuf>, String> {
    let paths: Vec<std::path::PathBuf> = request
        .get("paths")
        .and_then(Value::as_array)
        .ok_or("needs paths: a list")?
        .iter()
        .filter_map(Value::as_str)
        .map(std::path::PathBuf::from)
        .collect();
    let missing: Vec<String> = paths.iter().filter(|p| !engine::track_exists(p)).map(|p| p.display().to_string()).collect();
    if !missing.is_empty() {
        return Err(format!("not there: {}", missing.join(", ")));
    }
    let mut files = Vec::new();
    for path in paths {
        if path.is_dir() {
            files.extend(engine::scan_audio_files(&path));
        } else {
            files.push(path);
        }
    }
    Ok(files)
}

/// Carries `request` out on the UI thread and waits for the answer.
fn on_ui_thread(mut request: Value) -> Value {
    if request.get("cmd").and_then(Value::as_str) == Some("open") {
        match expand_paths(&request) {
            Ok(files) => request["files"] = files.iter().map(|f| f.to_string_lossy()).collect(),
            Err(error) => return json!({"ok": false, "error": error}),
        }
    }
    let (tx, rx) = mpsc::channel();
    let sent = slint::invoke_from_event_loop(move || {
        let answer = APP.with(|app| match app.borrow().as_ref() {
            Some(app) => handle(app, &request),
            None => Err("the app isn't ready".into()),
        });
        let _ = tx.send(answer);
    });
    if sent.is_err() {
        return json!({"ok": false, "error": "the app is closing"});
    }
    match rx.recv_timeout(Duration::from_secs(20)) {
        Ok(Ok(result)) => json!({"ok": true, "result": result}),
        Ok(Err(error)) => json!({"ok": false, "error": error}),
        Err(_) => json!({"ok": false, "error": "no answer from the UI thread in 20 s"}),
    }
}

fn arg_f64(request: &Value, key: &str) -> Result<f64, String> {
    request.get(key).and_then(Value::as_f64).filter(|v| v.is_finite()).ok_or_else(|| format!("needs {key}: a number"))
}

fn arg_str<'a>(request: &'a Value, key: &str) -> Result<&'a str, String> {
    request.get(key).and_then(Value::as_str).ok_or_else(|| format!("needs {key}: text"))
}

/// A window by name, as a `slint::Window`. `skin`: the skin's window, when
/// one is showing (the main window is then hidden).
fn window<'a>(
    app: &'a UiHandles,
    main: &'a ui::MainWindow,
    skin: Option<&'a slint_interpreter::ComponentInstance>,
    name: &str,
) -> Result<&'a slint::Window, String> {
    Ok(match name {
        "" | "main" => main.window(),
        "skin" => skin.ok_or("no skin is showing (see the skin command)")?.window(),
        "settings" => app.settings_window.window(),
        "statistics" => app.stats_window.window(),
        "docs" => app.docs_window.window(),
        "about" => app.about_window.window(),
        "playlists" => app.playlist_manager_window.window(),
        other => return Err(format!("no window {other:?}: main, skin, settings, statistics, docs, about or playlists")),
    })
}

pub(crate) fn handle(app: &UiHandles, request: &Value) -> Result<Value, String> {
    let main = app.main_window.upgrade().ok_or("the main window is gone")?;
    let cmd = arg_str(request, "cmd")?;
    let window_name = request.get("window").and_then(Value::as_str).unwrap_or("");
    let skin = app.skins.window().and_then(|w| w.upgrade());
    let done = Ok(Value::Null);
    match cmd {
        "commands" => Ok(COMMANDS.iter().map(|(c, args)| json!({"cmd": c, "args": args})).collect()),
        "status" => {
            let size = main.window().size().to_logical(main.window().scale_factor());
            Ok(json!({
                "now_playing": main.get_now_playing_text().as_str(),
                "playing": main.get_is_playing(),
                "position": main.get_position_seconds(),
                "duration": main.get_duration_seconds(),
                "volume": main.get_volume(),
                "overlay": main.get_modal().as_str(),
                "toast": main.get_toast().as_str(),
                "plugin_menu": app.plugins.menu_titles(),
                "window": {"width": size.width, "height": size.height},
                "settings_open": app.settings_window.window().is_visible(),
            }))
        }
        "playlist" => Ok(app
            .plugins
            .playlist()
            .iter()
            .map(|t| json!({"title": t.title, "artist": t.artist, "album": t.album, "duration": t.duration, "path": t.path}))
            .collect()),
        "play" => {
            main.invoke_menu_play_clicked();
            done
        }
        "pause" => {
            main.invoke_menu_pause_clicked();
            done
        }
        "toggle" => {
            main.invoke_play_pause_clicked();
            done
        }
        "stop" => {
            main.invoke_stop_clicked();
            done
        }
        "next" => {
            main.invoke_next_clicked();
            done
        }
        "previous" => {
            main.invoke_previous_clicked();
            done
        }
        "seek" => {
            let end = f64::from(main.get_duration_seconds()).max(0.0);
            main.invoke_seek_requested(arg_f64(request, "seconds")?.clamp(0.0, end) as f32);
            done
        }
        "volume" => {
            main.invoke_volume_changed(arg_f64(request, "value")?.clamp(0.0, 1.0) as f32);
            done
        }
        "open" => {
            // Searched already, off this thread (`on_ui_thread`).
            let files: Vec<std::path::PathBuf> = request
                .get("files")
                .and_then(Value::as_array)
                .ok_or("needs paths: a list")?
                .iter()
                .filter_map(Value::as_str)
                .map(std::path::PathBuf::from)
                .collect();
            let count = files.len();
            app.engine.send(engine::EngineCommand::AppendToPlaylist(files));
            Ok(json!({"added": count}))
        }
        "play_index" => {
            let index = arg_f64(request, "index")?;
            let count = app.plugins.playlist().len();
            if index < 0.0 || index >= count as f64 {
                return Err(format!("no row {index}: the playlist has {count}"));
            }
            main.invoke_row_clicked(index as i32);
            done
        }
        "show" => {
            match arg_str(request, "what")? {
                "settings" => {
                    // By number, or by name (its title, any case).
                    use crate::settings::PrefsTab;
                    let tab = match request.get("tab") {
                        None | Some(Value::Null) => None,
                        Some(Value::String(name)) => Some(
                            PrefsTab::ALL
                                .into_iter()
                                .find(|tab| tab.title().eq_ignore_ascii_case(name))
                                .ok_or_else(|| format!("no tab {name:?}"))?,
                        ),
                        Some(number) => {
                            let index = number.as_i64().ok_or("tab: a number or a name")?;
                            Some(*usize::try_from(index).ok().and_then(|i| PrefsTab::ALL.get(i)).ok_or_else(|| {
                                format!("no tab {index}: 0 to {}", PrefsTab::ALL.len() - 1)
                            })?)
                        }
                    };
                    if let Some(tab) = tab {
                        app.settings_window.set_current_tab(tab.index());
                    }
                    main.invoke_settings_clicked();
                }
                "statistics" => main.invoke_statistics_clicked(),
                "docs" => main.invoke_docs_clicked(),
                "welcome" => main.invoke_welcome_clicked(),
                "whats-new" => main.invoke_whats_new_clicked(),
                "year-review" => {
                    let year = arg_f64(request, "year")?;
                    if !(1970.0..=9999.0).contains(&year) {
                        return Err(format!("no year {year}"));
                    }
                    main.invoke_review_year_chosen(year as i32);
                }
                "plugins" => main.invoke_plugins_clicked(),
                "about" => main.invoke_about_clicked(),
                "playlists" => main.invoke_playlist_manager_clicked(),
                "sleep-timer" => main.invoke_sleep_timer_clicked(),
                other => return Err(format!("can't show {other:?}")),
            }
            done
        }
        "close" => {
            if window_name == "overlay" {
                let modal = main.get_modal();
                if !modal.is_empty() {
                    main.invoke_modal_closed(modal);
                }
            } else {
                window(app, &main, skin.as_ref(), window_name)?.hide().map_err(|e| e.to_string())?;
            }
            done
        }
        "screenshot" => {
            let target = window(app, &main, skin.as_ref(), window_name)?;
            if !target.is_visible() {
                return Err(format!("the {} window isn't open", if window_name.is_empty() { "main" } else { window_name }));
            }
            let shot = target.take_snapshot().map_err(|e| format!("couldn't take it: {e}"))?;
            if shot.width() == 0 || shot.height() == 0 {
                return Err("the window has no size (minimized?)".into());
            }
            let path = match request.get("path").and_then(Value::as_str) {
                // Only ever a picture: never another kind of file.
                Some(path) if path.to_ascii_lowercase().ends_with(".png") => std::path::PathBuf::from(path),
                Some(_) => return Err("path: must end in .png".into()),
                None => std::env::temp_dir().join(format!("openbar5000-{}.png", if window_name.is_empty() { "main" } else { window_name })),
            };
            let scale = target.scale_factor();
            let mut picture = image::RgbaImage::from_raw(shot.width(), shot.height(), shot.as_bytes().to_vec()).ok_or("an odd snapshot")?;
            // Part of it (logical pixels), for a closer look.
            let mut region = Value::Null;
            if let Some(r) = request.get("region").filter(|r| r.is_object()) {
                let at = |key: &str| r.get(key).and_then(Value::as_f64).map(|v| (v * f64::from(scale)).round().max(0.0) as u32);
                let (x, y) = (at("x").unwrap_or(0).min(picture.width() - 1), at("y").unwrap_or(0).min(picture.height() - 1));
                let width = at("width").unwrap_or(picture.width()).clamp(1, picture.width() - x);
                let height = at("height").unwrap_or(picture.height()).clamp(1, picture.height() - y);
                picture = image::imageops::crop_imm(&picture, x, y, width, height).to_image();
                region = json!({"x": x, "y": y, "width": width, "height": height});
            }
            // Bigger, for small details: each pixel a block (no blurring).
            let zoom = request.get("zoom").and_then(Value::as_f64).unwrap_or(1.0).clamp(1.0, 8.0) as u32;
            if zoom > 1 {
                let (w, h) = (picture.width() * zoom, picture.height() * zoom);
                if u64::from(w) * u64::from(h) > 40_000_000 {
                    return Err("too big zoomed: take a smaller region".into());
                }
                picture = image::imageops::resize(&picture, w, h, image::imageops::FilterType::Nearest);
            }
            picture.save(&path).map_err(|e| e.to_string())?;
            Ok(json!({"path": path.display().to_string(), "width": picture.width(), "height": picture.height(), "scale": scale, "zoom": zoom, "region": region}))
        }
        "click" => {
            let target = window(app, &main, skin.as_ref(), window_name)?;
            let position = LogicalPosition::new(arg_f64(request, "x")? as f32, arg_f64(request, "y")? as f32);
            let button = match request.get("button").and_then(Value::as_str).unwrap_or("left") {
                "left" => PointerEventButton::Left,
                "right" => PointerEventButton::Right,
                "middle" => PointerEventButton::Middle,
                other => return Err(format!("button {other:?}: left, right or middle")),
            };
            target.dispatch_event(WindowEvent::PointerMoved { position });
            target.dispatch_event(WindowEvent::PointerPressed { position, button });
            target.dispatch_event(WindowEvent::PointerReleased { position, button });
            done
        }
        "hover" => {
            let target = window(app, &main, skin.as_ref(), window_name)?;
            let position = LogicalPosition::new(arg_f64(request, "x")? as f32, arg_f64(request, "y")? as f32);
            target.dispatch_event(WindowEvent::PointerMoved { position });
            done
        }
        "scroll" => {
            let target = window(app, &main, skin.as_ref(), window_name)?;
            let position = LogicalPosition::new(arg_f64(request, "x")? as f32, arg_f64(request, "y")? as f32);
            let delta_y = request.get("dy").and_then(Value::as_f64).unwrap_or(0.0) as f32;
            let delta_x = request.get("dx").and_then(Value::as_f64).unwrap_or(0.0) as f32;
            target.dispatch_event(WindowEvent::PointerMoved { position });
            target.dispatch_event(WindowEvent::PointerScrolled { position, delta_x, delta_y });
            done
        }
        "key" => {
            let target = window(app, &main, skin.as_ref(), window_name)?;
            let text = arg_str(request, "text")?;
            if text.chars().count() > 1000 {
                return Err("text: at most 1000 characters at a time".into());
            }
            for c in text.chars() {
                let text: slint::SharedString = c.to_string().into();
                target.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
                target.dispatch_event(WindowEvent::KeyReleased { text });
            }
            done
        }
        "resize" => {
            let (width, height) = (arg_f64(request, "width")?, arg_f64(request, "height")?);
            let fits = |v: f64| (200.0..=8000.0).contains(&v);
            if !fits(width) || !fits(height) {
                return Err("width and height: 200 to 8000".into());
            }
            main.window().set_size(slint::LogicalSize::new(width as f32, height as f32));
            done
        }
        "themes" => {
            let themes = app.settings_window.get_themes();
            Ok(themes
                .iter()
                .map(|t| json!({"id": t.id.as_str(), "name": t.label.as_str(), "chosen": t.is_current, "custom": t.is_custom}))
                .collect())
        }
        "theme" => {
            let id = arg_str(request, "id")?;
            if !app.settings_window.get_themes().iter().any(|t| t.id == id) {
                return Err(format!("no theme {id:?} (see themes)"));
            }
            app.settings_window.invoke_theme_row_clicked(id.into());
            done
        }
        "plugins" => Ok(app
            .plugins
            .rows()
            .into_iter()
            .map(|r| {
                json!({"id": r.id, "name": r.name, "enabled": r.enabled, "status": r.status, "failed": r.failed,
                    "provides": r.provides, "permissions": r.permissions, "log": r.log})
            })
            .collect()),
        "plugins_reload" => {
            app.plugins.reload();
            done
        }
        "plugin_enable" => {
            let on = request.get("on").and_then(Value::as_bool).ok_or("needs on: true or false")?;
            app.plugins.set_enabled(arg_str(request, "id")?, on);
            done
        }
        "plugin_move" => {
            app.plugins.move_by(arg_str(request, "id")?, arg_f64(request, "by")?.clamp(-1000.0, 1000.0) as isize);
            done
        }
        "plugin_menu" => {
            let index = arg_f64(request, "index")? as i32;
            if index < 0 || index as usize >= app.plugins.menu_titles().len() {
                return Err(format!("no Plugins menu item {index}"));
            }
            main.invoke_plugin_menu_chosen(index);
            done
        }
        "drag" => {
            let target = window(app, &main, skin.as_ref(), window_name)?;
            let point = |key: &str| -> Result<LogicalPosition, String> {
                let p = request.get(key).ok_or_else(|| format!("needs {key}: {{x, y}}"))?;
                Ok(LogicalPosition::new(arg_f64(p, "x")? as f32, arg_f64(p, "y")? as f32))
            };
            let (from, to) = (point("from")?, point("to")?);
            let steps = request.get("steps").and_then(Value::as_u64).unwrap_or(8).clamp(1, 200) as u32;
            let button = PointerEventButton::Left;
            target.dispatch_event(WindowEvent::PointerMoved { position: from });
            target.dispatch_event(WindowEvent::PointerPressed { position: from, button });
            for step in 1..=steps {
                let t = step as f32 / steps as f32;
                let position = LogicalPosition::new(from.x + (to.x - from.x) * t, from.y + (to.y - from.y) * t);
                target.dispatch_event(WindowEvent::PointerMoved { position });
            }
            if request.get("release").and_then(Value::as_bool).unwrap_or(true) {
                target.dispatch_event(WindowEvent::PointerReleased { position: to, button });
            }
            done
        }
        "release" => {
            let target = window(app, &main, skin.as_ref(), window_name)?;
            let position = LogicalPosition::new(arg_f64(request, "x")? as f32, arg_f64(request, "y")? as f32);
            target.dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Left });
            done
        }
        "queue" => {
            let state = app.queue.state();
            let tracks = app.plugins.playlist();
            let describe = |indices: &[usize]| -> Vec<Value> {
                indices
                    .iter()
                    .map(|&i| json!({"index": i, "title": tracks.get(i).map_or("", |t| t.title.as_str())}))
                    .collect()
            };
            Ok(json!({
                "queued": describe(&state.queued),
                "upcoming": describe(&state.upcoming),
                "playing_from": main.get_queue_playing_from().as_str(),
                "current": main.get_queue_has_current().then(|| main.get_queue_current().title.to_string()),
                "rows_shown": {"queued": main.get_queue_queued().row_count(), "upcoming": main.get_queue_upcoming().row_count()},
            }))
        }
        "queue_action" => {
            let number = |key: &str| -> Result<i32, String> {
                let v = arg_f64(request, key)?;
                if v < 0.0 || v > i32::MAX as f64 { Err(format!("{key}: out of range")) } else { Ok(v as i32) }
            };
            match arg_str(request, "action")? {
                "add" => main.invoke_row_enqueue_clicked(number("index")?),
                "play_next" => main.invoke_row_play_next_clicked(number("index")?),
                "move" => main.invoke_queue_move(number("from")?, number("to")?),
                "remove" => main.invoke_queue_remove(number("position")?),
                "play_queued" => main.invoke_queue_play_queued(number("position")?),
                "play_upcoming" => main.invoke_queue_play_upcoming(number("position")?),
                "clear" => main.invoke_queue_clear(),
                other => return Err(format!("no queue action {other:?}")),
            }
            done
        }
        "view" => {
            if let Some(open) = request.get("focus").and_then(Value::as_bool) {
                main.set_focus_open(open);
            }
            if let Some(tab) = request.get("tab").and_then(Value::as_str) {
                if !crate::queue::FOCUS_TABS.contains(&tab) {
                    return Err(format!("no focus view tab {tab:?}: {}", crate::queue::FOCUS_TABS.join(", ")));
                }
                main.set_focus_tab(tab.into());
            }
            if let Some(open) = request.get("queue").and_then(Value::as_bool) {
                main.set_queue_open(open);
            }
            Ok(json!({"focus": main.get_focus_open(), "tab": main.get_focus_tab().as_str(), "queue": main.get_queue_open()}))
        }
        "skin" => {
            if let Some(id) = request.get("choose").and_then(Value::as_str) {
                if !id.is_empty() && !app.skins.available().iter().any(|s| s.id() == id) {
                    return Err(format!("no skin {id:?} (see the skin command)"));
                }
                app.skins.choose(id);
            }
            let skins: Vec<Value> = app.skins.available().iter().map(|s| json!({"id": s.id(), "title": s.title()})).collect();
            Ok(json!({
                "skins": skins,
                "chosen": app.skins.chosen(),
                "showing": app.skins.showing().map(|s| s.id()),
                "error": app.skins.error(),
            }))
        }
        "layout" => {
            if let Some(choice) = request.get("choose").and_then(Value::as_str) {
                if choice == "mine" {
                    if !main.get_has_own_layout() {
                        return Err("there's no layout of your own kept".into());
                    }
                    main.invoke_own_layout_chosen();
                } else {
                    let index = main
                        .get_layout_presets()
                        .iter()
                        .position(|title| title == choice)
                        .ok_or_else(|| format!("no layout {choice:?} (see presets)"))?;
                    main.invoke_layout_preset_chosen(index as i32);
                }
            }
            let presets: Vec<String> = main.get_layout_presets().iter().map(|t| t.to_string()).collect();
            let panels: Vec<Value> = main
                .get_panel_slots()
                .iter()
                .map(|slot| {
                    let mut panel = json!({"kind": slot.kind.as_str(), "label": slot.label.as_str(), "x": slot.x, "y": slot.y,
                                           "width": slot.width, "height": slot.height});
                    // A plugin's: whether its plugin is running to fill it.
                    if slot.kind.starts_with(crate::layout::PLUGIN_PANEL_PREFIX) {
                        panel["plugin_running"] = json!(slot.plugin_index >= 0);
                    }
                    panel
                })
                .collect();
            Ok(json!({"presets": presets, "mine": main.get_has_own_layout(), "panels": panels}))
        }
        "quit" => {
            let _ = slint::quit_event_loop();
            done
        }
        other => Err(format!("no command {other:?} (see commands)")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::net::TcpListener;

    #[test]
    fn only_json_objects_with_the_token_are_carried_out() {
        let request = r#"{"cmd": "status", "token": "s3cret"}"#;
        assert!(matches!(check(request, Some("s3cret")), Line::Request(_)));
        assert!(matches!(check(request, None), Line::Request(_)));
        assert_eq!(check(r#"{"cmd": "status"}"#, Some("s3cret")), Line::Refuse("wrong or missing token"));
        assert_eq!(check(r#"{"cmd": "status", "token": "guess"}"#, Some("s3cret")), Line::Refuse("wrong or missing token"));
        // A web page's request starts with its request line: hung up on.
        assert_eq!(check("POST / HTTP/1.1", None), Line::HangUp);
        assert_eq!(check("GET /?cmd=quit HTTP/1.1", None), Line::HangUp);
        assert_eq!(check("[1, 2]", None), Line::HangUp);
        assert_eq!(check("\"status\"", None), Line::HangUp);
    }

    #[test]
    fn lines_are_read_whole_and_never_too_long() {
        let mut reader = std::io::Cursor::new(b"one\r\ntwo\n\nthree".to_vec());
        assert_eq!(read_line(&mut reader).as_deref(), Some("one"));
        assert_eq!(read_line(&mut reader).as_deref(), Some("two"));
        assert_eq!(read_line(&mut reader).as_deref(), Some(""));
        assert_eq!(read_line(&mut reader).as_deref(), Some("three"));
        assert_eq!(read_line(&mut reader), None);
        // Exactly the limit is fine; one byte more without an end isn't.
        let mut fits = vec![b'a'; MAX_LINE];
        fits.push(b'\n');
        assert_eq!(read_line(&mut std::io::Cursor::new(fits)).map(|l| l.len()), Some(MAX_LINE));
        assert_eq!(read_line(&mut std::io::Cursor::new(vec![b'a'; MAX_LINE + 10])), None);
        assert_eq!(read_line(&mut std::io::Cursor::new(b"\xff\xfe\n".to_vec())), None);
    }

    /// A client: sends `input`, and returns all it gets back once the app
    /// hangs up (or stops sending).
    fn talk(token: Option<&'static str>, input: &[u8]) -> (String, usize) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let carried_out = std::sync::Arc::new(AtomicUsize::new(0));
        let counted = carried_out.clone();
        let server = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            serve(stream, token, |request| {
                counted.fetch_add(1, Ordering::SeqCst);
                json!({"ok": true, "result": request["cmd"]})
            });
        });
        let mut client = TcpStream::connect(("127.0.0.1", port)).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        client.write_all(input).unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        let mut answer = String::new();
        let _ = client.read_to_string(&mut answer);
        server.join().unwrap();
        (answer, carried_out.load(Ordering::SeqCst))
    }

    #[test]
    fn a_client_gets_one_answer_a_line() {
        let (answer, carried_out) = talk(Some("t"), b"{\"cmd\": \"status\", \"token\": \"t\"}\n\n{\"cmd\": \"quit\"}\n");
        let lines: Vec<Value> = answer.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["result"], "status");
        assert_eq!(lines[1]["error"], "wrong or missing token");
        assert_eq!(carried_out, 1);
    }

    #[test]
    fn a_web_page_is_hung_up_on_before_anything_runs() {
        // A browser's POST to the port, with a request in its body.
        let post = b"POST / HTTP/1.1\r\nHost: 127.0.0.1:47500\r\nContent-Type: text/plain\r\n\r\n{\"cmd\": \"quit\"}\n";
        let (answer, carried_out) = talk(None, post);
        assert_eq!((answer.as_str(), carried_out), ("", 0));
    }

    #[test]
    fn an_endless_line_is_hung_up_on() {
        let (answer, carried_out) = talk(None, &vec![b'{'; MAX_LINE + 100]);
        assert_eq!((answer.as_str(), carried_out), ("", 0));
    }

    /// A client of the app's server on `port`: each of `lines` sent, and
    /// the answers.
    fn ask(port: u16, lines: &[Value]) -> Vec<Value> {
        let mut client = TcpStream::connect(("127.0.0.1", port)).unwrap();
        client.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
        let mut reader = BufReader::new(client.try_clone().unwrap());
        lines
            .iter()
            .map(|line| {
                writeln!(client, "{line}").unwrap();
                let mut answer = String::new();
                reader.read_line(&mut answer).unwrap();
                serde_json::from_str(&answer).unwrap()
            })
            .collect()
    }

    #[test]
    fn the_server_answers_whoever_has_the_token_and_turns_away_a_crowd() {
        let app = crate::app_tests::App::new();
        let port = listen(app.handles.clone(), 0, Some("s3cret".into())).unwrap();
        // The test backend runs no event loop to hand requests to: the
        // answer says the app can't take them, rather than hanging.
        let answers = ask(
            port,
            &[
                json!({"cmd": "status", "token": "s3cret"}),
                json!({"cmd": "status"}),
                json!({"cmd": "open", "paths": ["/no/such/song.mp3"], "token": "s3cret"}),
            ],
        );
        assert_eq!(answers[0], json!({"ok": false, "error": "the app is closing"}));
        assert_eq!(answers[1], json!({"ok": false, "error": "wrong or missing token"}));
        assert_eq!(answers[2]["error"], "not there: /no/such/song.mp3");
        // Clients past the most served at once are told so, and hung up on.
        let crowd: Vec<TcpStream> = (0..MAX_CLIENTS).map(|_| TcpStream::connect(("127.0.0.1", port)).unwrap()).collect();
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while CLIENTS.load(Ordering::SeqCst) < MAX_CLIENTS {
            assert!(std::time::Instant::now() < deadline, "the crowd never got served");
            std::thread::sleep(Duration::from_millis(10));
        }
        let mut turned_away = String::new();
        let one_more = TcpStream::connect(("127.0.0.1", port)).unwrap();
        one_more.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        BufReader::new(one_more).read_line(&mut turned_away).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&turned_away).unwrap()["error"], "too many clients");
        drop(crowd);
        while CLIENTS.load(Ordering::SeqCst) > 0 {
            assert!(std::time::Instant::now() < deadline, "the crowd never left");
            std::thread::sleep(Duration::from_millis(10));
        }
        stop();
        assert!(APP.with(|app| app.borrow().is_none()));
        // A port taken already: not listening, nothing worse.
        let taken = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        assert_eq!(listen(app.handles.clone(), taken.local_addr().unwrap().port(), None), None);
    }

    #[test]
    fn open_searches_folders_and_names_whats_missing() {
        let dir = std::env::temp_dir().join(format!("openbar5000-control-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("inner")).unwrap();
        std::fs::write(dir.join("a.mp3"), b"").unwrap();
        std::fs::write(dir.join("inner/b.flac"), b"").unwrap();
        std::fs::write(dir.join("notes.txt"), b"").unwrap();
        let mut files = expand_paths(&json!({"paths": [dir]})).unwrap();
        files.sort();
        assert_eq!(files, [dir.join("a.mp3"), dir.join("inner/b.flac")]);
        let missing = expand_paths(&json!({"paths": [dir.join("gone.mp3")]})).unwrap_err();
        assert!(missing.contains("gone.mp3"), "{missing}");
        assert!(expand_paths(&json!({})).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
