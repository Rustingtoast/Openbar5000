//! `openbar5000-mcp`: an MCP server for testing Openbar5000 with an AI agent.
//!
//! It speaks the Model Context Protocol over stdin/stdout (JSON-RPC, one
//! message per line) and offers tools to launch the app, drive it like a
//! user would, and look at it: screenshots come back as images. Behind the
//! tools is the app's remote control (`app::control`), which the app only
//! switches on when launched with `OPENBAR5000_CONTROL` set -- as `launch`
//! does.
//!
//! # Setting it up
//!
//! ```sh
//! cargo build -p app -p openbar5000-mcp
//! claude mcp add openbar5000 -- target/debug/openbar5000-mcp
//! ```
//!
//! The app is looked for next to this program (`target/debug/openbar5000`),
//! or at `OPENBAR5000_BIN`. `launch` runs it with settings of its own in a
//! temporary folder unless told otherwise, so testing never touches your
//! own library, statistics or preferences.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// The protocol version answered when the client doesn't say.
const PROTOCOL: &str = "2025-06-18";
/// The app's remote control port (see `app::control::DEFAULT_PORT`).
const DEFAULT_PORT: u16 = 47_500;

/// The tools: name, description, and their input's JSON schema.
fn tools() -> Value {
    let window = json!({"type": "string", "enum": ["main", "skin", "settings", "statistics", "docs", "about", "playlists"], "description": "Which window (default: main)."});
    let none = json!({"type": "object", "properties": {}});
    json!([
        {"name": "launch", "description": "Starts Openbar5000 with the remote control on, and waits until it answers. Closes one already started by this server first. By default it gets its own empty settings, library and statistics in a temporary folder; isolated: false uses your real ones.",
         "inputSchema": {"type": "object", "properties": {
            "isolated": {"type": "boolean", "description": "Own temporary settings (default true)."},
            "fresh": {"type": "boolean", "description": "With isolated: start from empty settings rather than the last launch's (default false)."},
            "plugins": {"type": "string", "description": "A folder of plugins to load, besides the usual plugin folders (put next to the app)."}}}},
        {"name": "status", "description": "What's playing, playing or not, position and duration (seconds), volume, the overlay showing, the toast message, the Plugins menu, the window size and whether Preferences is open.", "inputSchema": none},
        {"name": "screenshot", "description": "A picture of one of the app's windows (main, skin, settings, statistics, docs, about, playlists: the Playlist Manager), as it is now. The window must be open (see show). For small details (cut-off text, alignment, a pixel off), take a region and zoom in.", "inputSchema": {"type": "object", "properties": {
            "window": window,
            "region": {"type": "object", "description": "Only this part, in logical pixels (as for click).", "properties": {"x": {"type": "number"}, "y": {"type": "number"}, "width": {"type": "number"}, "height": {"type": "number"}}},
            "zoom": {"type": "integer", "minimum": 1, "maximum": 8, "description": "Each pixel shown this many times bigger, unblurred (default 1)."}}}},
        {"name": "hover", "description": "Moves the pointer to a point in a window without clicking, to see hover effects and tooltips (wait a moment, then take a screenshot).", "inputSchema": {"type": "object", "required": ["x", "y"], "properties": {"window": window, "x": {"type": "number"}, "y": {"type": "number"}}}},
        {"name": "scroll", "description": "Scrolls with the mouse wheel at a point in a window. Negative dy scrolls down (towards the end), positive up; about 40 per wheel notch.", "inputSchema": {"type": "object", "required": ["x", "y", "dy"], "properties": {"window": window, "x": {"type": "number"}, "y": {"type": "number"}, "dy": {"type": "number"}, "dx": {"type": "number"}}}},
        {"name": "playback", "description": "Presses a playback control.", "inputSchema": {"type": "object", "required": ["action"], "properties": {"action": {"type": "string", "enum": ["play", "pause", "toggle", "stop", "next", "previous"]}}}},
        {"name": "seek", "description": "Jumps to a position in the song.", "inputSchema": {"type": "object", "required": ["seconds"], "properties": {"seconds": {"type": "number"}}}},
        {"name": "volume", "description": "Sets the volume.", "inputSchema": {"type": "object", "required": ["value"], "properties": {"value": {"type": "number", "minimum": 0, "maximum": 1}}}},
        {"name": "open", "description": "Adds audio files, or every audio file in folders, to the playlist.", "inputSchema": {"type": "object", "required": ["paths"], "properties": {"paths": {"type": "array", "items": {"type": "string"}}}}},
        {"name": "playlist", "description": "The playlist's tracks, in order.", "inputSchema": none},
        {"name": "play_index", "description": "Plays a playlist row (from 0).", "inputSchema": {"type": "object", "required": ["index"], "properties": {"index": {"type": "integer", "minimum": 0}}}},
        {"name": "show", "description": "Opens a window or overlay, as its menu item would.", "inputSchema": {"type": "object", "required": ["what"], "properties": {
            "what": {"type": "string", "enum": ["settings", "statistics", "docs", "welcome", "whats-new", "year-review", "plugins", "about", "playlists", "sleep-timer"]},
            "tab": {"type": ["integer", "string"], "description": "For settings: the tab, by name or from 0 (Appearance, Visualizations, Lyrics, Spectrum Analyzer, Equalizer, Media Library, Output, Integrations, Plugins)."},
            "year": {"type": "integer", "description": "For year-review."}}}},
        {"name": "close", "description": "Closes a window, or the overlay over the main window (window: overlay).", "inputSchema": {"type": "object", "required": ["window"], "properties": {"window": {"type": "string", "enum": ["overlay", "settings", "statistics", "docs", "about", "playlists"]}}}},
        {"name": "click", "description": "Clicks at a point in a window, in logical pixels from its top left (a screenshot's pixels divided by its scale).", "inputSchema": {"type": "object", "required": ["x", "y"], "properties": {"window": window, "x": {"type": "number"}, "y": {"type": "number"}, "button": {"type": "string", "enum": ["left", "right", "middle"], "description": "Which mouse button (default: left); right opens context menus."}}}},
        {"name": "key", "description": "Types text into a window's focused item. \"\\n\" is Return, \"\\u001b\" Escape.", "inputSchema": {"type": "object", "required": ["text"], "properties": {"window": window, "text": {"type": "string"}}}},
        {"name": "resize", "description": "Resizes the main window (logical pixels).", "inputSchema": {"type": "object", "required": ["width", "height"], "properties": {"width": {"type": "number"}, "height": {"type": "number"}}}},
        {"name": "themes", "description": "The themes (built in, custom and from plugins), and which is chosen.", "inputSchema": none},
        {"name": "theme", "description": "Chooses a theme by id (see themes).", "inputSchema": {"type": "object", "required": ["id"], "properties": {"id": {"type": "string"}}}},
        {"name": "plugins", "description": "Lists the plugins (status, errors, logs) or changes them: reload, enable, disable, move (by places), or menu (runs a Plugins menu item by index, see status).", "inputSchema": {"type": "object", "properties": {
            "action": {"type": "string", "enum": ["list", "reload", "enable", "disable", "move", "menu"]},
            "id": {"type": "string"}, "by": {"type": "integer"}, "index": {"type": "integer"}}}},
        {"name": "drag", "description": "Drags with the left button: presses at from, moves to to in steps, releases there (e.g. reordering the queue, moving a divider). Logical pixels, as for click.", "inputSchema": {"type": "object", "required": ["from", "to"], "properties": {"window": window,
            "from": {"type": "object", "required": ["x", "y"], "properties": {"x": {"type": "number"}, "y": {"type": "number"}}},
            "to": {"type": "object", "required": ["x", "y"], "properties": {"x": {"type": "number"}, "y": {"type": "number"}}},
            "steps": {"type": "integer", "minimum": 1, "maximum": 200, "description": "Moves on the way (default 8)."},
            "release": {"type": "boolean", "description": "Let go at the end (default true). false keeps the button down, to take a screenshot mid-drag; then call release."}}}},
        {"name": "release", "description": "Lets go of the mouse button a drag with release: false kept down, at a point.", "inputSchema": {"type": "object", "required": ["x", "y"], "properties": {"window": window, "x": {"type": "number"}, "y": {"type": "number"}}}},
        {"name": "queue", "description": "What plays next: the tracks queued, where the playlist goes on after them (playlist indices and titles), what the views show. With action, changes it: add / play_next (index: a playlist row), move (from, to: queue positions), remove / play_queued (position), play_upcoming (position in upcoming), clear.", "inputSchema": {"type": "object", "properties": {
            "action": {"type": "string", "enum": ["add", "play_next", "move", "remove", "play_queued", "play_upcoming", "clear"]},
            "index": {"type": "integer", "minimum": 0}, "position": {"type": "integer", "minimum": 0},
            "from": {"type": "integer", "minimum": 0}, "to": {"type": "integer", "minimum": 0}}}},
        {"name": "view", "description": "Opens or closes the focus view (Now Playing) and picks its tab, or opens/closes the queue sheet. Answers what's open.", "inputSchema": {"type": "object", "properties": {
            "focus": {"type": "boolean"}, "tab": {"type": "string", "enum": ["album", "vinyl", "lyrics", "queue"]}, "queue": {"type": "boolean"}}}},
        {"name": "skin", "description": "The skins plugins bring (id, title), the one chosen and the one showing, and why it isn't if it isn't (compile errors, with file:line). choose: a skin's id, or \"\" for the classic window. A showing skin's window is screenshot and clicked as window \"skin\".", "inputSchema": {"type": "object", "properties": {
            "choose": {"type": "string"}}}},
        {"name": "layout", "description": "The layouts View > Layouts offers (built-in and plugins') and the panels placed now, with where they are; choose one by its title, or \"mine\" for the user's own.", "inputSchema": {"type": "object", "properties": {
            "choose": {"type": "string"}}}},
        {"name": "log", "description": "The last lines of the launched app's log: warnings, errors, panics.", "inputSchema": {"type": "object", "properties": {"lines": {"type": "integer", "minimum": 1, "description": "Default 60."}}}},
        {"name": "quit", "description": "Closes the app.", "inputSchema": none},
        {"name": "command", "description": "Sends any remote control command, for those without a tool of their own (cmd \"commands\" lists them).", "inputSchema": {"type": "object", "required": ["cmd"], "properties": {"cmd": {"type": "string"}, "args": {"type": "object"}}}}
    ])
}

/// What this server keeps between calls.
struct Server {
    port: u16,
    child: Option<Child>,
    log: Option<PathBuf>,
    /// The app's token (`OPENBAR5000_CONTROL_TOKEN`): new for each launch,
    /// so only this server can drive the app it started.
    token: String,
}

/// A token no one could guess: random-keyed hashes (std seeds each
/// `RandomState` from the system's random numbers), as hex.
fn new_token() -> String {
    use std::hash::{BuildHasher, Hasher};
    (0..4)
        .map(|i| {
            let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
            hasher.write_u64(i);
            hasher.write_u128(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
            format!("{:016x}", hasher.finish())
        })
        .collect()
}

/// A tool's answer: content for the client, and whether it's an error.
struct Reply {
    content: Vec<Value>,
    error: bool,
}

impl Reply {
    fn text(text: impl Into<String>) -> Self {
        Self { content: vec![json!({"type": "text", "text": text.into()})], error: false }
    }
    fn error(text: impl Into<String>) -> Self {
        Self { error: true, ..Self::text(text) }
    }
}

impl Server {
    /// Sends one request to the app; its result, or the app's error.
    fn request(&self, mut request: Value) -> Result<Value, String> {
        request["token"] = self.token.clone().into();
        let stream = TcpStream::connect_timeout(&([127, 0, 0, 1], self.port).into(), Duration::from_secs(2))
            .map_err(|e| format!("the app isn't answering on port {} ({e}): launch it first", self.port))?;
        stream.set_read_timeout(Some(Duration::from_secs(30))).ok();
        let mut writer = stream.try_clone().map_err(|e| e.to_string())?;
        writeln!(writer, "{request}").map_err(|e| e.to_string())?;
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).map_err(|e| e.to_string())?;
        let answer: Value = serde_json::from_str(&line).map_err(|e| format!("an odd answer: {e}: {line}"))?;
        if answer["ok"] == true {
            Ok(answer["result"].clone())
        } else {
            Err(answer["error"].as_str().unwrap_or("failed").to_string())
        }
    }

    /// A request, its result as the reply (`null` as "Done.").
    fn pass(&self, request: Value) -> Reply {
        match self.request(request) {
            Ok(Value::Null) => Reply::text("Done."),
            Ok(result) => Reply::text(serde_json::to_string_pretty(&result).unwrap_or_default()),
            Err(e) => Reply::error(e),
        }
    }

    fn call(&mut self, name: &str, args: &Value) -> Reply {
        let with = |cmd: &str, keys: &[&str]| {
            let mut request = json!({"cmd": cmd});
            for key in keys {
                if let Some(value) = args.get(*key) {
                    request[*key] = value.clone();
                }
            }
            request
        };
        match name {
            "launch" => self.launch(args),
            "status" | "playlist" | "themes" | "quit" => {
                let reply = self.pass(json!({"cmd": name}));
                if name == "quit" {
                    self.wait_for_exit();
                }
                reply
            }
            "playback" => match args["action"].as_str() {
                Some(action) => self.pass(json!({"cmd": action})),
                None => Reply::error("needs action"),
            },
            "seek" => self.pass(with("seek", &["seconds"])),
            "volume" => self.pass(with("volume", &["value"])),
            "open" => self.pass(with("open", &["paths"])),
            "play_index" => self.pass(with("play_index", &["index"])),
            "show" => self.pass(with("show", &["what", "tab", "year"])),
            "close" => self.pass(with("close", &["window"])),
            "click" => self.pass(with("click", &["window", "x", "y", "button"])),
            "scroll" => self.pass(with("scroll", &["window", "x", "y", "dx", "dy"])),
            "hover" => self.pass(with("hover", &["window", "x", "y"])),
            "key" => self.pass(with("key", &["window", "text"])),
            "resize" => self.pass(with("resize", &["width", "height"])),
            "theme" => self.pass(with("theme", &["id"])),
            "screenshot" => self.screenshot(args),
            "plugins" => match args["action"].as_str().unwrap_or("list") {
                "list" => self.pass(json!({"cmd": "plugins"})),
                "reload" => self.pass(json!({"cmd": "plugins_reload"})),
                "enable" | "disable" => self.pass(json!({"cmd": "plugin_enable", "id": args["id"], "on": args["action"] == "enable"})),
                "move" => self.pass(with("plugin_move", &["id", "by"])),
                "menu" => self.pass(with("plugin_menu", &["index"])),
                other => Reply::error(format!("no action {other:?}")),
            },
            "drag" => self.pass(with("drag", &["window", "from", "to", "steps", "release"])),
            "release" => self.pass(with("release", &["window", "x", "y"])),
            "queue" => match args["action"].as_str() {
                None => self.pass(json!({"cmd": "queue"})),
                Some(_) => self.pass(with("queue_action", &["action", "index", "position", "from", "to"])),
            },
            "view" => self.pass(with("view", &["focus", "tab", "queue"])),
            "layout" => self.pass(with("layout", &["choose"])),
            "skin" => self.pass(with("skin", &["choose"])),
            "log" => self.log(args["lines"].as_u64().unwrap_or(60) as usize),
            "command" => {
                let mut request = args.get("args").cloned().filter(Value::is_object).unwrap_or_else(|| json!({}));
                request["cmd"] = args["cmd"].clone();
                self.pass(request)
            }
            other => Reply::error(format!("no tool {other:?}")),
        }
    }

    /// The app's program: `OPENBAR5000_BIN`, or next to this one.
    fn app_path() -> Result<PathBuf, String> {
        if let Some(path) = std::env::var_os("OPENBAR5000_BIN") {
            return Ok(PathBuf::from(path));
        }
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let path = exe.with_file_name(format!("openbar5000{}", std::env::consts::EXE_SUFFIX));
        if path.is_file() {
            Ok(path)
        } else {
            Err(format!("no app at {}: build it (cargo build -p app) or set OPENBAR5000_BIN", path.display()))
        }
    }

    fn launch(&mut self, args: &Value) -> Reply {
        if self.child.is_some() {
            let _ = self.request(json!({"cmd": "quit"}));
            self.wait_for_exit();
        }
        // Anything on the port: another app (ours or not), or another program.
        if TcpStream::connect_timeout(&([127, 0, 0, 1], self.port).into(), Duration::from_millis(500)).is_ok() {
            return Reply::error(format!(
                "another Openbar5000 is already listening on port {}: quit it first (the quit tool), or set OPENBAR5000_CONTROL to another port for this server",
                self.port
            ));
        }
        let app = match Self::app_path() {
            Ok(app) => app,
            Err(e) => return Reply::error(e),
        };
        let home = std::env::temp_dir().join("openbar5000-mcp");
        let config = home.join("config");
        if args["fresh"] == true {
            let _ = std::fs::remove_dir_all(&config);
        }
        let _ = std::fs::create_dir_all(&config);
        let log = home.join("app.log");
        let Ok(log_file) = std::fs::File::create(&log) else { return Reply::error(format!("can't write {}", log.display())) };
        let mut command = Command::new(&app);
        command
            .env("OPENBAR5000_CONTROL", self.port.to_string())
            .env("OPENBAR5000_CONTROL_TOKEN", {
                self.token = new_token();
                self.token.clone()
            })
            .env("OPENBAR5000_NO_CRASH_REPORTS", "1")
            .env("RUST_LOG", std::env::var("RUST_LOG").unwrap_or_else(|_| "info".into()))
            .stdin(Stdio::null())
            .stdout(log_file.try_clone().map(Stdio::from).unwrap_or_else(|_| Stdio::null()))
            .stderr(Stdio::from(log_file));
        if args["isolated"] != false {
            command.env("XDG_CONFIG_HOME", &config).env("APPDATA", &config);
            #[cfg(target_os = "macos")]
            command.env("HOME", &home);
        }
        // Plugins to try: linked into the plugins folder next to the app.
        if let Some(folder) = args["plugins"].as_str() {
            let target = app.with_file_name("plugins");
            if let Err(e) = copy_dir(std::path::Path::new(folder), &target) {
                return Reply::error(format!("couldn't put the plugins next to the app: {e}"));
            }
        }
        let child = match command.spawn() {
            Ok(child) => child,
            Err(e) => return Reply::error(format!("couldn't start {}: {e}", app.display())),
        };
        self.child = Some(child);
        self.log = Some(log);
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(60) {
            if let Some(Ok(Some(status))) = self.child.as_mut().map(Child::try_wait) {
                self.child = None;
                return Reply::error(format!("the app stopped at once ({status}):\n{}", self.tail(40)));
            }
            if let Ok(status) = self.request(json!({"cmd": "status"})) {
                return Reply::text(format!(
                    "Openbar5000 is running (port {}, log {}).\n{}",
                    self.port,
                    self.log.as_ref().map(|l| l.display().to_string()).unwrap_or_default(),
                    serde_json::to_string_pretty(&status).unwrap_or_default()
                ));
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        Reply::error(format!("the app didn't answer within a minute:\n{}", self.tail(40)))
    }

    fn wait_for_exit(&mut self) {
        if let Some(mut child) = self.child.take() {
            let started = Instant::now();
            while started.elapsed() < Duration::from_secs(10) {
                if let Ok(Some(_)) = child.try_wait() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn screenshot(&self, args: &Value) -> Reply {
        let window = args["window"].as_str().unwrap_or("main");
        let path = std::env::temp_dir().join(format!("openbar5000-mcp-{window}.png"));
        let mut request = json!({"cmd": "screenshot", "window": window, "path": path.display().to_string()});
        for key in ["region", "zoom"] {
            if let Some(value) = args.get(key) {
                request[key] = value.clone();
            }
        }
        match self.request(request) {
            Ok(info) => match std::fs::read(&path) {
                Ok(bytes) => Reply {
                    content: vec![
                        json!({"type": "image", "data": base64(&bytes), "mimeType": "image/png"}),
                        json!({"type": "text", "text": format!("{window}: {}x{} pixels at scale {}, zoom {} (saved to {})", info["width"], info["height"], info["scale"], info["zoom"], path.display())}),
                    ],
                    error: false,
                },
                Err(e) => Reply::error(format!("couldn't read {}: {e}", path.display())),
            },
            Err(e) => Reply::error(e),
        }
    }

    /// The log's last `lines` lines.
    fn tail(&self, lines: usize) -> String {
        let Some(text) = self.log.as_ref().and_then(|log| std::fs::read_to_string(log).ok()) else {
            return "(no log: the app wasn't launched by this server)".into();
        };
        // Without the terminal colour codes.
        let plain = strip_ansi(&text);
        let all: Vec<&str> = plain.lines().collect();
        all[all.len().saturating_sub(lines)..].join("\n")
    }

    fn log(&self, lines: usize) -> Reply {
        Reply::text(self.tail(lines))
    }
}

/// Copies `from` into `to`, folders and all.
fn copy_dir(from: &std::path::Path, to: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), target)?;
        }
    }
    Ok(())
}

fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // ESC [ ... a letter
            for c in chars.by_ref() {
                if c.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(*chunk.get(1).unwrap_or(&0)) << 8) | u32::from(*chunk.get(2).unwrap_or(&0));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// Answers one JSON-RPC message; `None` for a notification.
fn answer(server: &mut Server, message: &Value) -> Option<Value> {
    let id = message.get("id")?.clone();
    let method = message["method"].as_str().unwrap_or_default();
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": message["params"]["protocolVersion"].as_str().unwrap_or(PROTOCOL),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "openbar5000", "version": env!("CARGO_PKG_VERSION")},
            "instructions": "Drives Openbar5000 for testing. Call launch first; then screenshot to look at it, show/click/key to use it, and log to see warnings and panics."
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tools()})),
        "tools/call" => {
            let name = message["params"]["name"].as_str().unwrap_or_default();
            let args = message["params"].get("arguments").cloned().unwrap_or_else(|| json!({}));
            let reply = server.call(name, &args);
            Ok(json!({"content": reply.content, "isError": reply.error}))
        }
        _ => Err(json!({"code": -32601, "message": format!("no method {method}")})),
    };
    Some(match result {
        Ok(result) => json!({"jsonrpc": "2.0", "id": id, "result": result}),
        Err(error) => json!({"jsonrpc": "2.0", "id": id, "error": error}),
    })
}

fn main() {
    let port = std::env::var("OPENBAR5000_CONTROL").ok().and_then(|p| p.parse().ok()).unwrap_or(DEFAULT_PORT);
    let mut server = Server { port, child: None, log: None, token: String::new() };
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(message) => answer(&mut server, &message),
            Err(e) => Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": e.to_string()}})),
        };
        if let Some(reply) = reply {
            let _ = writeln!(stdout, "{reply}");
            let _ = stdout.flush();
        }
    }
    // The client went away: so does the app it launched.
    if server.child.is_some() {
        let _ = server.request(json!({"cmd": "quit"}));
        server.wait_for_exit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_the_standard() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foo"), "Zm9v");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
        assert_eq!(base64(&[0xff, 0xfe, 0x00]), "//4A");
    }

    #[test]
    fn colour_codes_are_taken_out_of_the_log() {
        assert_eq!(strip_ansi("\u{1b}[2mtime\u{1b}[0m \u{1b}[32m INFO\u{1b}[0m hi"), "time  INFO hi");
    }

    #[test]
    fn every_tool_has_a_name_description_and_schema() {
        let tools = tools();
        let tools = tools.as_array().unwrap();
        assert!(tools.len() >= 18);
        let mut names = std::collections::HashSet::new();
        for tool in tools {
            let name = tool["name"].as_str().unwrap();
            assert!(names.insert(name), "{name} twice");
            assert!(tool["description"].as_str().is_some_and(|d| d.len() > 10), "{name}");
            assert_eq!(tool["inputSchema"]["type"], "object", "{name}");
        }
    }

    #[test]
    fn the_handshake_and_listing_work_without_an_app() {
        let mut server = Server { port: 1, child: None, log: None, token: String::new() };
        let init = answer(&mut server, &json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-03-26"}})).unwrap();
        assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
        assert!(init["result"]["capabilities"]["tools"].is_object());
        assert!(answer(&mut server, &json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).is_none());
        let list = answer(&mut server, &json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})).unwrap();
        assert!(list["result"]["tools"].as_array().unwrap().iter().any(|t| t["name"] == "screenshot"));
        let unknown = answer(&mut server, &json!({"jsonrpc": "2.0", "id": 3, "method": "nope"})).unwrap();
        assert_eq!(unknown["error"]["code"], -32601);
        // No app: a tool error that says to launch it, not a crash.
        let status = answer(&mut server, &json!({"jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": {"name": "status"}})).unwrap();
        assert_eq!(status["result"]["isError"], true);
        assert!(status["result"]["content"][0]["text"].as_str().unwrap().contains("launch"));
    }

    /// A stand-in for the app on a port of its own: answers each request
    /// with `answer`, and keeps them, for the test to look at.
    struct FakeApp {
        port: u16,
        requests: std::sync::Arc<std::sync::Mutex<Vec<Value>>>,
    }

    impl FakeApp {
        fn start(answer: impl Fn(&Value) -> String + Send + 'static) -> Self {
            let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
            let port = listener.local_addr().unwrap().port();
            let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            let kept = requests.clone();
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { return };
                    let mut line = String::new();
                    if BufReader::new(stream.try_clone().unwrap()).read_line(&mut line).is_err() {
                        continue;
                    }
                    let request: Value = serde_json::from_str(&line).unwrap();
                    let reply = answer(&request);
                    kept.lock().unwrap().push(request);
                    let _ = writeln!(&stream, "{reply}");
                }
            });
            Self { port, requests }
        }

        /// The requests made, without the token.
        fn requests(&self) -> Vec<Value> {
            let mut requests = self.requests.lock().unwrap().clone();
            for request in &mut requests {
                request.as_object_mut().unwrap().remove("token");
            }
            requests
        }

        fn server(&self) -> Server {
            Server { port: self.port, child: None, log: None, token: "t0k".into() }
        }
    }

    fn ok(result: Value) -> String {
        json!({"ok": true, "result": result}).to_string()
    }

    fn text(reply: &Reply) -> &str {
        reply.content[0]["text"].as_str().unwrap()
    }

    #[test]
    fn every_tool_asks_the_app_for_what_it_says() {
        let app = FakeApp::start(|_| ok(Value::Null));
        let mut server = app.server();
        let calls = [
            ("status", json!({}), json!({"cmd": "status"})),
            ("playlist", json!({}), json!({"cmd": "playlist"})),
            ("themes", json!({}), json!({"cmd": "themes"})),
            ("playback", json!({"action": "next"}), json!({"cmd": "next"})),
            ("seek", json!({"seconds": 12}), json!({"cmd": "seek", "seconds": 12})),
            ("volume", json!({"value": 0.5}), json!({"cmd": "volume", "value": 0.5})),
            ("open", json!({"paths": ["/m"]}), json!({"cmd": "open", "paths": ["/m"]})),
            ("play_index", json!({"index": 2}), json!({"cmd": "play_index", "index": 2})),
            ("show", json!({"what": "settings", "tab": 3}), json!({"cmd": "show", "what": "settings", "tab": 3})),
            ("close", json!({"window": "docs"}), json!({"cmd": "close", "window": "docs"})),
            ("click", json!({"x": 1, "y": 2}), json!({"cmd": "click", "x": 1, "y": 2})),
            ("scroll", json!({"x": 1, "y": 2, "dy": -3}), json!({"cmd": "scroll", "x": 1, "y": 2, "dy": -3})),
            ("hover", json!({"window": "about", "x": 1, "y": 2}), json!({"cmd": "hover", "window": "about", "x": 1, "y": 2})),
            ("key", json!({"text": "a"}), json!({"cmd": "key", "text": "a"})),
            ("resize", json!({"width": 900, "height": 600}), json!({"cmd": "resize", "width": 900, "height": 600})),
            ("theme", json!({"id": "dark"}), json!({"cmd": "theme", "id": "dark"})),
            ("plugins", json!({}), json!({"cmd": "plugins"})),
            ("plugins", json!({"action": "reload"}), json!({"cmd": "plugins_reload"})),
            ("plugins", json!({"action": "enable", "id": "x"}), json!({"cmd": "plugin_enable", "id": "x", "on": true})),
            ("plugins", json!({"action": "disable", "id": "x"}), json!({"cmd": "plugin_enable", "id": "x", "on": false})),
            ("plugins", json!({"action": "move", "id": "x", "by": -1}), json!({"cmd": "plugin_move", "id": "x", "by": -1})),
            ("plugins", json!({"action": "menu", "index": 0}), json!({"cmd": "plugin_menu", "index": 0})),
            ("drag", json!({"from": {"x": 1, "y": 1}, "to": {"x": 2, "y": 2}}), json!({"cmd": "drag", "from": {"x": 1, "y": 1}, "to": {"x": 2, "y": 2}})),
            ("release", json!({"x": 1, "y": 1}), json!({"cmd": "release", "x": 1, "y": 1})),
            ("queue", json!({}), json!({"cmd": "queue"})),
            ("queue", json!({"action": "add", "index": 1}), json!({"cmd": "queue_action", "action": "add", "index": 1})),
            ("view", json!({"focus": true}), json!({"cmd": "view", "focus": true})),
            ("layout", json!({"choose": "mine"}), json!({"cmd": "layout", "choose": "mine"})),
            ("skin", json!({"choose": ""}), json!({"cmd": "skin", "choose": ""})),
            ("command", json!({"cmd": "status", "args": {"x": 1}}), json!({"cmd": "status", "x": 1})),
            ("command", json!({"cmd": "status", "args": "not an object"}), json!({"cmd": "status"})),
        ];
        for (tool, args, _) in &calls {
            let reply = server.call(tool, args);
            assert!(!reply.error, "{tool}: {}", text(&reply));
            assert_eq!(text(&reply), "Done.");
        }
        let expected: Vec<Value> = calls.iter().map(|(_, _, request)| request.clone()).collect();
        assert_eq!(app.requests(), expected);
        // Every request carries the token.
        assert!(app.requests.lock().unwrap().iter().all(|r| r["token"] == "t0k"));
    }

    #[test]
    fn tools_without_what_they_need_say_so_without_asking_the_app() {
        let app = FakeApp::start(|_| ok(Value::Null));
        let mut server = app.server();
        for (tool, args, says) in [
            ("playback", json!({}), "needs action"),
            ("plugins", json!({"action": "explode"}), "no action \"explode\""),
            ("nonsense", json!({}), "no tool \"nonsense\""),
        ] {
            let reply = server.call(tool, &args);
            assert!(reply.error);
            assert_eq!(text(&reply), says);
        }
        assert!(app.requests().is_empty());
    }

    #[test]
    fn the_apps_answers_and_errors_are_passed_on() {
        let app = FakeApp::start(|request| match request["cmd"].as_str().unwrap() {
            "status" => ok(json!({"playing": true})),
            "seek" => json!({"ok": false, "error": "no song"}).to_string(),
            "volume" => json!({"ok": false}).to_string(),
            _ => "not json at all".into(),
        });
        let mut server = app.server();
        let status = server.call("status", &json!({}));
        assert!(!status.error);
        assert_eq!(serde_json::from_str::<Value>(text(&status)).unwrap(), json!({"playing": true}));
        let seek = server.call("seek", &json!({"seconds": 1}));
        assert!(seek.error);
        assert_eq!(text(&seek), "no song");
        assert_eq!(text(&server.call("volume", &json!({"value": 1}))), "failed");
        let odd = server.call("themes", &json!({}));
        assert!(odd.error && text(&odd).contains("an odd answer"), "{}", text(&odd));
    }

    #[test]
    fn a_screenshot_comes_back_as_the_picture_and_its_size() {
        let app = FakeApp::start(|request| {
            let path = request["path"].as_str().unwrap();
            if request["window"] == "about" {
                return json!({"ok": false, "error": "the about window isn't open"}).to_string();
            }
            if request["window"] != "gone" {
                std::fs::write(path, b"\x89PNG").unwrap();
            } else {
                let _ = std::fs::remove_file(path);
            }
            ok(json!({"width": 10, "height": 20, "scale": 1.0, "zoom": request["zoom"].as_u64().unwrap_or(1)}))
        });
        let mut server = app.server();
        let shot = server.call("screenshot", &json!({"window": "docs", "zoom": 2, "region": {"x": 0}}));
        assert!(!shot.error);
        assert_eq!(shot.content[0], json!({"type": "image", "data": "iVBORw==", "mimeType": "image/png"}));
        let caption = shot.content[1]["text"].as_str().unwrap();
        assert!(caption.starts_with("docs: 10x20 pixels at scale 1.0, zoom 2"), "{caption}");
        assert_eq!(app.requests()[0]["region"], json!({"x": 0}));
        let closed = server.call("screenshot", &json!({"window": "about"}));
        assert!(closed.error && text(&closed).contains("isn't open"));
        let unread = server.call("screenshot", &json!({"window": "gone"}));
        assert!(unread.error && text(&unread).starts_with("couldn't read"));
    }

    #[test]
    fn the_log_is_its_last_lines_without_colour_codes() {
        let mut server = Server { port: 1, child: None, log: None, token: String::new() };
        assert!(text(&server.call("log", &json!({}))).contains("wasn't launched"));
        let dir = std::env::temp_dir().join(format!("openbar5000-mcp-log-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let log = dir.join("app.log");
        let lines: Vec<String> = (0..100).map(|i| format!("\u{1b}[32mline {i}\u{1b}[0m")).collect();
        std::fs::write(&log, lines.join("\n")).unwrap();
        server.log = Some(log);
        assert_eq!(text(&server.call("log", &json!({"lines": 2}))), "line 98\nline 99");
        assert_eq!(text(&server.call("log", &json!({}))).lines().count(), 60);
        assert_eq!(text(&server.call("log", &json!({"lines": 1000}))).lines().count(), 100);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn plugins_are_copied_folders_and_all() {
        let dir = std::env::temp_dir().join(format!("openbar5000-mcp-copy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let from = dir.join("from");
        std::fs::create_dir_all(from.join("one/inner")).unwrap();
        std::fs::write(from.join("one/plugin.toml"), "id = \"one\"").unwrap();
        std::fs::write(from.join("one/inner/x.lua"), "-- x").unwrap();
        copy_dir(&from, &dir.join("to")).unwrap();
        assert_eq!(std::fs::read_to_string(dir.join("to/one/inner/x.lua")).unwrap(), "-- x");
        assert_eq!(std::fs::read_to_string(dir.join("to/one/plugin.toml")).unwrap(), "id = \"one\"");
        assert!(copy_dir(&dir.join("missing"), &dir.join("to2")).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn quitting_waits_for_the_app_to_end() {
        let app = FakeApp::start(|_| ok(Value::Null));
        let mut server = app.server();
        // A program that ends at once, as the app does when told to quit.
        let child = if cfg!(windows) {
            Command::new("cmd").args(["/C", "exit"]).spawn()
        } else {
            Command::new("true").spawn()
        };
        server.child = Some(child.unwrap());
        let started = Instant::now();
        assert_eq!(text(&server.call("quit", &json!({}))), "Done.");
        assert!(server.child.is_none());
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(app.requests(), [json!({"cmd": "quit"})]);
    }

    #[test]
    fn a_tool_call_goes_through_json_rpc() {
        let app = FakeApp::start(|_| ok(json!({"volume": 1.0})));
        let mut server = app.server();
        let reply = answer(
            &mut server,
            &json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": "status", "arguments": {}}}),
        )
        .unwrap();
        assert_eq!(reply["id"], 7);
        assert_eq!(reply["result"]["isError"], false);
        let ping = answer(&mut server, &json!({"jsonrpc": "2.0", "id": "p", "method": "ping"})).unwrap();
        assert_eq!(ping["result"], json!({}));
        // No arguments at all: taken as none.
        let bare = answer(&mut server, &json!({"jsonrpc": "2.0", "id": 8, "method": "tools/call", "params": {"name": "playlist"}})).unwrap();
        assert_eq!(bare["result"]["isError"], false);
    }

    #[test]
    fn the_app_is_found_next_to_this_program_or_where_it_says() {
        // Next to the test program there's none: it says how to get one.
        if std::env::var_os("OPENBAR5000_BIN").is_none() {
            match Server::app_path() {
                Ok(path) => assert!(path.is_file()),
                Err(e) => assert!(e.contains("OPENBAR5000_BIN"), "{e}"),
            }
        }
    }

    #[test]
    fn tokens_are_long_and_never_the_same() {
        let tokens: std::collections::HashSet<String> = (0..100).map(|_| new_token()).collect();
        assert_eq!(tokens.len(), 100);
        assert!(tokens.iter().all(|t| t.len() == 64 && t.chars().all(|c| c.is_ascii_hexdigit())));
    }
}
