//! Last.fm scrobbling: what's played here, also sent to the user's Last.fm
//! profile -- on top of the app's own play counts and statistics, never in
//! place of them. Nothing is sent until the user connects an account in
//! Preferences > Integrations; the app keeps counting plays either way.
//!
//! - **Connecting** is Last.fm's desktop flow: the app asks for a token,
//!   opens Last.fm in the browser for the user to allow it, and trades the
//!   token for a session key once they have. The app never sees the
//!   password.
//! - **Now playing** is sent as each song starts.
//! - **A play** is the app's own (see `wiring::Listening`): half the song or
//!   four minutes, whichever is first -- Last.fm's rule too, which also
//!   asks for songs longer than 30 seconds, with an artist and a title.
//!   Each is kept in the database (`lastfm_queue`) until Last.fm has it, so
//!   plays made offline, or just before quitting, are sent later. They go
//!   50 at a time, the most Last.fm takes in one request.
//!
//! The network is used on a thread of its own ([`run`]); its replies are
//! handled on the UI thread by [`LastFm::poll`].

use crate::settings::Settings;
use crate::store::Store;
use crossbeam_channel::{Receiver, Sender};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

// (Unused in test builds: there the app is wired to a stand-in, see
// `wiring::NoNetwork`.)
#[cfg_attr(test, allow(dead_code))]
const API_ROOT: &str = "https://ws.audioscrobbler.com/2.0/";
const AUTH_PAGE: &str = "https://www.last.fm/api/auth/";
/// The most plays one `track.scrobble` takes.
pub const BATCH: usize = 50;
/// Songs this long or shorter aren't scrobbled (Last.fm's rule).
pub const MIN_SONG: Duration = Duration::from_secs(30);
/// The first wait before trying again after Last.fm couldn't be reached;
/// doubled each time after, up to [`MAX_RETRY`].
const FIRST_RETRY: Duration = Duration::from_secs(30);
const MAX_RETRY: Duration = Duration::from_secs(30 * 60);
/// How often to ask whether the user has allowed the app yet, and for how
/// long (Last.fm's tokens last an hour; few take more than minutes).
const CHECK_ALLOWED_EVERY: Duration = Duration::from_secs(3);
const CONNECT_FOR: Duration = Duration::from_secs(15 * 60);

/// Last.fm's API account for this app, set when the app is built
/// (`OPENBAR5000_LASTFM_API_KEY` and `OPENBAR5000_LASTFM_API_SECRET`):
/// release builds have one, so users only press Connect.
const BUILT_IN_KEY: Option<&str> = option_env!("OPENBAR5000_LASTFM_API_KEY");
const BUILT_IN_SECRET: Option<&str> = option_env!("OPENBAR5000_LASTFM_API_SECRET");

/// An API account: every request names the key and is signed with the
/// secret.
#[derive(Clone, Debug, PartialEq)]
pub struct Credentials {
    pub key: String,
    pub secret: String,
}

/// Whether this build came with an API account (else the user can enter
/// their own, from <https://www.last.fm/api/account/create>).
pub fn has_built_in_account() -> bool {
    built_in().is_some()
}

fn built_in() -> Option<Credentials> {
    let key = BUILT_IN_KEY?.trim();
    let secret = BUILT_IN_SECRET?.trim();
    (!key.is_empty() && !secret.is_empty()).then(|| Credentials { key: key.into(), secret: secret.into() })
}

/// The API account to use: the user's own if they've entered one, else the
/// build's; `None` with neither.
pub fn credentials(settings: &Settings) -> Option<Credentials> {
    let (key, secret) = (settings.lastfm_api_key.trim(), settings.lastfm_api_secret.trim());
    if !key.is_empty() && !secret.is_empty() {
        return Some(Credentials { key: key.into(), secret: secret.into() });
    }
    built_in()
}

/// One play, as Last.fm takes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scrobble {
    pub artist: String,
    pub title: String,
    pub album: String,
    pub album_artist: String,
    pub track_number: Option<u32>,
    /// The song's length.
    pub seconds: Option<u32>,
    /// When the song started, Unix seconds.
    pub played_at: i64,
}

impl Scrobble {
    /// `track`, started at `played_at` -- or `None` if Last.fm wouldn't
    /// take it: no artist or title, or 30 seconds long or less.
    pub fn of(track: &engine::Track, played_at: i64) -> Option<Self> {
        let m = &track.metadata;
        let artist = [m.artist.trim(), m.album_artist.trim()].into_iter().find(|a| !a.is_empty())?;
        let title = m.title.trim();
        if title.is_empty() || m.duration <= MIN_SONG {
            return None;
        }
        Some(Self {
            artist: artist.into(),
            title: title.into(),
            album: m.album.trim().into(),
            album_artist: m.album_artist.trim().into(),
            track_number: m.track_number,
            seconds: u32::try_from(m.duration.as_secs()).ok(),
            played_at,
        })
    }

    /// Its fields as request parameters, `suffix` after each name
    /// (`[0]`, `[1]`... in a batch); empty ones left out.
    fn params(&self, suffix: &str, with_time: bool) -> Vec<(String, String)> {
        let mut params = vec![(format!("artist{suffix}"), self.artist.clone()), (format!("track{suffix}"), self.title.clone())];
        if with_time {
            params.push((format!("timestamp{suffix}"), self.played_at.to_string()));
        }
        if !self.album.is_empty() {
            params.push((format!("album{suffix}"), self.album.clone()));
        }
        // Only when it's someone else: Last.fm takes it as a compilation's.
        if !self.album_artist.is_empty() && self.album_artist != self.artist {
            params.push((format!("albumArtist{suffix}"), self.album_artist.clone()));
        }
        if let Some(number) = self.track_number.filter(|n| *n > 0) {
            params.push((format!("trackNumber{suffix}"), number.to_string()));
        }
        if let Some(seconds) = self.seconds.filter(|s| *s > 0) {
            params.push((format!("duration{suffix}"), seconds.to_string()));
        }
        params
    }
}

// --- requests -----------------------------------------------------------------

/// What went wrong with a request.
#[derive(Clone, Debug, PartialEq)]
pub enum ApiError {
    /// Last.fm wasn't reached, or answered with something that isn't its
    /// API's (a proxy's page, a server error): worth trying again later.
    Network(String),
    /// Last.fm's own error, by its number (see
    /// <https://www.last.fm/api/errorcodes>).
    Service { code: u32, message: String },
}

impl ApiError {
    /// Worth trying again later, unchanged: Last.fm busy or not reached.
    fn is_temporary(&self) -> bool {
        // 8: backend error; 11: offline; 16: temporarily unavailable;
        // 29: too many requests.
        matches!(self, Self::Network(_) | Self::Service { code: 8 | 11 | 16 | 29, .. })
    }

    /// The session key isn't accepted any more (the user took the app's
    /// permission back on Last.fm).
    fn is_session_gone(&self) -> bool {
        matches!(self, Self::Service { code: 9, .. })
    }

    /// The API account is turned down: wrong key or secret, or suspended.
    fn is_account_problem(&self) -> bool {
        matches!(self, Self::Service { code: 10 | 13 | 26, .. })
    }

    fn describe(&self) -> String {
        match self {
            Self::Network(e) => e.clone(),
            Self::Service { code, message } => format!("{message} (error {code})"),
        }
    }
}

/// The signature Last.fm checks: the MD5 of every parameter's name and
/// value, sorted by name, then the secret (`format` left out).
pub fn signature(params: &[(String, String)], secret: &str) -> String {
    use md5::{Digest, Md5};
    let mut sorted: Vec<&(String, String)> = params.iter().filter(|(name, _)| name != "format").collect();
    sorted.sort_by(|a, b| a.0.as_bytes().cmp(b.0.as_bytes()));
    let mut hasher = Md5::new();
    for (name, value) in sorted {
        hasher.update(name.as_bytes());
        hasher.update(value.as_bytes());
    }
    hasher.update(secret.as_bytes());
    hasher.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// A call to `method` with `params`: the key added, signed, as JSON.
fn signed(method: &str, mut params: Vec<(String, String)>, credentials: &Credentials) -> Vec<(String, String)> {
    params.push(("method".into(), method.into()));
    params.push(("api_key".into(), credentials.key.clone()));
    let sig = signature(&params, &credentials.secret);
    params.push(("api_sig".into(), sig));
    params.push(("format".into(), "json".into()));
    params
}

/// A reply's JSON, or the error it reports.
fn parse(body: &str) -> Result<serde_json::Value, ApiError> {
    let value: serde_json::Value = serde_json::from_str(body)
        .map_err(|_| ApiError::Network("Last.fm answered with something that isn't its API's".into()))?;
    if let Some(code) = value.get("error").and_then(serde_json::Value::as_u64) {
        let message = value.get("message").and_then(serde_json::Value::as_str).unwrap_or("Last.fm turned it down");
        return Err(ApiError::Service { code: code as u32, message: message.into() });
    }
    Ok(value)
}

/// How requests reach Last.fm: over HTTPS in the app ([`Http`]), made up
/// in tests.
pub trait Transport: Send {
    /// POSTs `form` to the API, returning the reply's body -- whatever its
    /// HTTP status, since Last.fm reports its errors in it. `Err` only when
    /// no reply came.
    fn post(&self, form: &[(String, String)]) -> Result<String, String>;
}

/// Last.fm over HTTPS.
#[cfg_attr(test, allow(dead_code))]
pub struct Http {
    agent: ureq::Agent,
}

impl Default for Http {
    fn default() -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .user_agent(crate::artist_info::USER_AGENT)
            .http_status_as_error(false)
            .build()
            .into();
        Self { agent }
    }
}

impl Transport for Http {
    fn post(&self, form: &[(String, String)]) -> Result<String, String> {
        let mut response = self
            .agent
            .post(API_ROOT)
            .send_form(form.iter().map(|(name, value)| (name.as_str(), value.as_str())))
            .map_err(|e| format!("couldn't reach Last.fm: {e}"))?;
        response.body_mut().read_to_string().map_err(|e| format!("couldn't read Last.fm's answer: {e}"))
    }
}

/// Work for the network thread.
#[derive(Debug)]
enum Job {
    Token,
    Session { token: String },
    NowPlaying { session: String, scrobble: Scrobble },
    Scrobble { session: String, batch: Vec<(i64, Scrobble)> },
}

/// What came of a [`Job`].
#[derive(Debug)]
enum Reply {
    Token(Result<String, ApiError>),
    /// The account's name and session key.
    Session(Result<(String, String), ApiError>),
    NowPlaying(Result<(), ApiError>),
    /// The plays sent (by their ids in the queue).
    Scrobbled { ids: Vec<i64>, result: Result<(), ApiError> },
}

fn call(transport: &dyn Transport, form: &[(String, String)]) -> Result<serde_json::Value, ApiError> {
    parse(&transport.post(form).map_err(ApiError::Network)?)
}

fn text_at<'a>(value: &'a serde_json::Value, path: &[&str]) -> Option<&'a str> {
    path.iter().try_fold(value, |v, key| v.get(key))?.as_str()
}

fn work(transport: &dyn Transport, credentials: &Credentials, job: Job) -> Reply {
    match job {
        Job::Token => Reply::Token(call(transport, &signed("auth.getToken", Vec::new(), credentials)).and_then(|v| {
            text_at(&v, &["token"]).map(str::to_string).ok_or_else(|| ApiError::Network("Last.fm gave no token".into()))
        })),
        Job::Session { token } => {
            let form = signed("auth.getSession", vec![("token".into(), token)], credentials);
            Reply::Session(call(transport, &form).and_then(|v| {
                match (text_at(&v, &["session", "name"]), text_at(&v, &["session", "key"])) {
                    (Some(name), Some(key)) => Ok((name.to_string(), key.to_string())),
                    _ => Err(ApiError::Network("Last.fm gave no session".into())),
                }
            }))
        }
        Job::NowPlaying { session, scrobble } => {
            let mut params = scrobble.params("", false);
            params.push(("sk".into(), session));
            Reply::NowPlaying(call(transport, &signed("track.updateNowPlaying", params, credentials)).map(drop))
        }
        Job::Scrobble { session, batch } => {
            let mut params: Vec<(String, String)> =
                batch.iter().enumerate().flat_map(|(i, (_, s))| s.params(&format!("[{i}]"), true)).collect();
            params.push(("sk".into(), session));
            let result = call(transport, &signed("track.scrobble", params, credentials)).map(drop);
            Reply::Scrobbled { ids: batch.into_iter().map(|(id, _)| id).collect(), result }
        }
    }
}

/// The network thread: does each job in turn, until the app's side goes.
fn run(transport: Box<dyn Transport>, jobs: Receiver<(Credentials, Job)>, replies: Sender<Reply>) {
    for (credentials, job) in jobs {
        if replies.send(work(transport.as_ref(), &credentials, job)).is_err() {
            return;
        }
    }
}

/// The page where the user allows the app, for `token`.
pub fn auth_url(credentials: &Credentials, token: &str) -> String {
    format!("{AUTH_PAGE}?api_key={}&token={}", credentials.key, token)
}

// --- the app's side -------------------------------------------------------------

/// What Preferences shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub connected: bool,
    pub connecting: bool,
    /// Neither the build nor the user has an API account.
    pub needs_account: bool,
    pub text: String,
}

#[derive(Default)]
struct State {
    /// Waiting for the user to allow the app: the token, when it was got,
    /// and when to ask next. (`Some` with no token while asking for one.)
    connecting: Option<Connecting>,
    /// A batch of plays is on its way.
    sending: bool,
    /// When to try sending again after a failure, and how long the wait
    /// after the next failure is.
    retry_at: Option<Instant>,
    backoff: Option<Duration>,
    /// What's wrong right now, for the status line.
    problem: Option<String>,
    /// The API account was turned down: nothing is sent until it changes.
    account_refused: bool,
    /// Requests sent whose replies haven't been handled yet.
    in_flight: usize,
}

struct Connecting {
    token: Option<String>,
    since: Instant,
    next_check: Instant,
    checking: bool,
}

/// Told of every change of [`Status`].
type StatusListener = Box<dyn Fn(&Status)>;

pub struct LastFm {
    store: Rc<Store>,
    settings: Rc<RefCell<Settings>>,
    jobs: Sender<(Credentials, Job)>,
    replies: Receiver<Reply>,
    state: RefCell<State>,
    /// Told of every change of [`Status`].
    on_status: RefCell<StatusListener>,
    /// Opens Last.fm's page for the user to allow the app.
    open_page: Box<dyn Fn(&str)>,
}

impl LastFm {
    /// Starts the network thread with `transport`. Plays left waiting from
    /// before are sent as soon as [`Self::poll`] runs.
    pub fn new(store: Rc<Store>, settings: Rc<RefCell<Settings>>, transport: Box<dyn Transport>, open_page: Box<dyn Fn(&str)>) -> Rc<Self> {
        let (jobs, job_rx) = crossbeam_channel::unbounded();
        let (reply_tx, replies) = crossbeam_channel::unbounded();
        if !crate::platform::spawn("openbar5000-lastfm", move || run(transport, job_rx, reply_tx)) {
            tracing::warn!("Last.fm: no thread to send from; nothing will be sent this time");
        }
        Rc::new(Self {
            store,
            settings,
            jobs,
            replies,
            state: RefCell::default(),
            on_status: RefCell::new(Box::new(|_| {})),
            open_page,
        })
    }

    /// Calls `show` with the status now and on every change.
    pub fn on_status(&self, show: impl Fn(&Status) + 'static) {
        show(&self.status());
        *self.on_status.borrow_mut() = Box::new(show);
    }

    fn session(&self) -> Option<String> {
        let session = self.settings.borrow().lastfm_session.clone();
        (!session.is_empty()).then_some(session)
    }

    /// The database (for saving settings).
    pub fn store(&self) -> Rc<Store> {
        self.store.clone()
    }

    /// Whether replies may be on their way or a wait is running: the
    /// timer calling [`Self::poll`] runs while this is so.
    pub fn wants_poll(&self) -> bool {
        self.busy() || !self.replies.is_empty()
    }

    pub fn is_connected(&self) -> bool {
        self.session().is_some()
    }

    fn credentials(&self) -> Option<Credentials> {
        credentials(&self.settings.borrow())
    }

    fn send(&self, job: Job) -> bool {
        let sent = match self.credentials() {
            Some(credentials) => self.jobs.send((credentials, job)).is_ok(),
            None => false,
        };
        if sent {
            self.state.borrow_mut().in_flight += 1;
        }
        sent
    }

    pub fn status(&self) -> Status {
        let state = self.state.borrow();
        let settings = self.settings.borrow();
        let needs_account = self.credentials().is_none();
        let connected = !settings.lastfm_session.is_empty();
        let waiting = if connected { self.store.queued_scrobble_count() } else { 0 };
        let text = if let Some(connecting) = &state.connecting {
            if connecting.token.is_some() {
                "Allow Openbar5000 on the Last.fm page that opened in your browser; this connects by itself once you have.".into()
            } else {
                "Asking Last.fm\u{2026}".into()
            }
        } else if connected {
            let mut text = format!("Connected as {}.", settings.lastfm_user);
            if waiting > 0 {
                text.push_str(&format!(" {waiting} play{} waiting to be sent.", if waiting == 1 { "" } else { "s" }));
            }
            if let Some(problem) = &state.problem {
                text.push(' ');
                text.push_str(problem);
            }
            text
        } else if let Some(problem) = &state.problem {
            problem.clone()
        } else if needs_account {
            "This copy of Openbar5000 was built without a Last.fm API account: enter your own below.".into()
        } else {
            "Not connected.".into()
        };
        Status { connected, connecting: state.connecting.is_some(), needs_account, text }
    }

    fn changed(&self) {
        let status = self.status();
        (self.on_status.borrow())(&status);
    }

    /// Connect: asks Last.fm for a token, then opens its page for the user
    /// to allow the app.
    pub fn connect(&self) {
        {
            let mut state = self.state.borrow_mut();
            if state.connecting.is_some() {
                return;
            }
            state.problem = None;
            state.account_refused = false;
            let now = Instant::now();
            state.connecting = Some(Connecting { token: None, since: now, next_check: now, checking: true });
        }
        if !self.send(Job::Token) {
            let mut state = self.state.borrow_mut();
            state.connecting = None;
            state.problem = Some("Last.fm needs an API account first: enter one below.".into());
        }
        self.changed();
    }

    /// Stops waiting for the user to allow the app.
    pub fn cancel(&self) {
        self.state.borrow_mut().connecting = None;
        self.changed();
    }

    /// Forgets the account, and the plays not sent to it yet. The app's own
    /// statistics are untouched.
    pub fn disconnect(&self) {
        {
            let mut settings = self.settings.borrow_mut();
            settings.lastfm_user.clear();
            settings.lastfm_session.clear();
            settings.save(&self.store);
        }
        self.store.clear_scrobbles();
        let mut state = self.state.borrow_mut();
        *state = State { in_flight: state.in_flight, ..State::default() };
        drop(state);
        self.changed();
    }

    /// The user's own API account was changed: tried again from now.
    pub fn account_changed(&self) {
        let mut state = self.state.borrow_mut();
        state.account_refused = false;
        state.problem = None;
        state.retry_at = None;
        drop(state);
        self.changed();
    }

    /// A song started playing: shown as now playing, if connected.
    pub fn now_playing(&self, scrobble: Option<Scrobble>) {
        let (Some(session), Some(scrobble)) = (self.session(), scrobble) else { return };
        if self.state.borrow().account_refused {
            return;
        }
        self.send(Job::NowPlaying { session, scrobble });
        // (Its reply is waited for: it may say the connection is gone.)
        self.changed();
    }

    /// A play counted (see `wiring::Listening`): kept to send, if connected.
    pub fn played(&self, scrobble: Option<Scrobble>) {
        let Some(scrobble) = scrobble else { return };
        if !self.is_connected() {
            return;
        }
        self.store.queue_scrobble(&scrobble);
        self.send_waiting();
        self.changed();
    }

    /// Sends the oldest plays waiting, unless some are on their way or it's
    /// not time to try again yet.
    fn send_waiting(&self) {
        let Some(session) = self.session() else { return };
        {
            let state = self.state.borrow();
            if state.sending || state.account_refused || state.retry_at.is_some_and(|at| Instant::now() < at) {
                return;
            }
        }
        let batch = self.store.queued_scrobbles(BATCH);
        if batch.is_empty() {
            return;
        }
        if self.send(Job::Scrobble { session, batch }) {
            self.state.borrow_mut().sending = true;
        }
    }

    /// Whether [`Self::poll`] has anything to do: replies may come, or
    /// it's waiting to try again. (While not, the timer driving it can
    /// rest.)
    pub fn busy(&self) -> bool {
        let state = self.state.borrow();
        state.connecting.is_some()
            || state.sending
            || state.in_flight > 0
            || (state.retry_at.is_some() && !state.account_refused && self.is_connected())
    }

    /// Handles the network thread's replies, asks again whether the user
    /// has allowed the app, and sends plays waiting.
    pub fn poll(&self) {
        let mut any = false;
        while let Ok(reply) = self.replies.try_recv() {
            {
                let mut state = self.state.borrow_mut();
                state.in_flight = state.in_flight.saturating_sub(1);
            }
            self.handle(reply);
            any = true;
        }
        self.check_allowed();
        if self.state.borrow().retry_at.is_some_and(|at| Instant::now() >= at) {
            self.state.borrow_mut().retry_at = None;
            any = true;
        }
        self.send_waiting();
        if any {
            self.changed();
        }
    }

    fn check_allowed(&self) {
        let token = {
            let mut state = self.state.borrow_mut();
            let Some(connecting) = state.connecting.as_mut() else { return };
            let now = Instant::now();
            if now.duration_since(connecting.since) > CONNECT_FOR {
                state.connecting = None;
                state.problem = Some("Not connected: Last.fm wasn't allowed in time. Press Connect to try again.".into());
                drop(state);
                self.changed();
                return;
            }
            if connecting.checking || now < connecting.next_check {
                return;
            }
            let Some(token) = connecting.token.clone() else { return };
            connecting.checking = true;
            token
        };
        if !self.send(Job::Session { token }) {
            self.state.borrow_mut().connecting = None;
            self.changed();
        }
    }

    fn handle(&self, reply: Reply) {
        match reply {
            Reply::Token(result) => {
                let mut state = self.state.borrow_mut();
                let Some(connecting) = state.connecting.as_mut() else { return };
                match result {
                    Ok(token) => {
                        connecting.token = Some(token.clone());
                        connecting.checking = false;
                        connecting.next_check = Instant::now() + CHECK_ALLOWED_EVERY;
                        drop(state);
                        if let Some(credentials) = self.credentials() {
                            (self.open_page)(&auth_url(&credentials, &token));
                        }
                    }
                    Err(e) => {
                        state.connecting = None;
                        state.problem = Some(format!("Couldn't connect to Last.fm: {}", e.describe()));
                    }
                }
            }
            Reply::Session(result) => {
                let mut state = self.state.borrow_mut();
                let Some(connecting) = state.connecting.as_mut() else { return };
                connecting.checking = false;
                connecting.next_check = Instant::now() + CHECK_ALLOWED_EVERY;
                match result {
                    Ok((name, key)) => {
                        *state = State { in_flight: state.in_flight, ..State::default() };
                        drop(state);
                        let mut settings = self.settings.borrow_mut();
                        settings.lastfm_user = name;
                        settings.lastfm_session = key;
                        settings.save(&self.store);
                    }
                    // 14: not allowed yet -- asked again in a moment. A
                    // network hiccup: the same.
                    Err(ApiError::Service { code: 14, .. }) => {}
                    Err(e) if e.is_temporary() => {}
                    Err(e) => {
                        state.connecting = None;
                        state.problem = Some(format!("Couldn't connect to Last.fm: {}", e.describe()));
                    }
                }
            }
            Reply::NowPlaying(result) => match result {
                Err(e) if e.is_session_gone() => self.session_gone(),
                Err(e) if e.is_account_problem() => self.account_refused(&e),
                Err(e) => tracing::debug!("Last.fm didn't take now playing: {}", e.describe()),
                Ok(()) => {}
            },
            Reply::Scrobbled { ids, result } => {
                self.state.borrow_mut().sending = false;
                match result {
                    Ok(()) => {
                        self.store.remove_scrobbles(&ids);
                        let mut state = self.state.borrow_mut();
                        state.backoff = None;
                        state.problem = None;
                    }
                    Err(e) if e.is_session_gone() => self.session_gone(),
                    Err(e) if e.is_account_problem() => self.account_refused(&e),
                    Err(e) if e.is_temporary() => {
                        tracing::info!("Last.fm: plays not sent yet: {}", e.describe());
                        let mut state = self.state.borrow_mut();
                        let wait = state.backoff.map_or(FIRST_RETRY, |b| (b * 2).min(MAX_RETRY));
                        state.backoff = Some(wait);
                        state.retry_at = Some(Instant::now() + wait);
                        state.problem = Some("Last.fm can't be reached right now: they'll be sent later.".into());
                    }
                    // Turned down for what they are (a field Last.fm won't
                    // take): sending them again won't change that, and
                    // they'd hold up every play after them.
                    Err(e) => {
                        tracing::warn!("Last.fm turned down {} plays: {}", ids.len(), e.describe());
                        self.store.remove_scrobbles(&ids);
                    }
                }
            }
        }
    }

    /// The user took the app's permission back on Last.fm: not connected
    /// any more. Plays waiting are kept for an account connected again.
    fn session_gone(&self) {
        let mut settings = self.settings.borrow_mut();
        settings.lastfm_session.clear();
        settings.save(&self.store);
        drop(settings);
        let mut state = self.state.borrow_mut();
        state.retry_at = None;
        state.problem = Some("Last.fm no longer accepts this connection: press Connect to connect again.".into());
    }

    fn account_refused(&self, error: &ApiError) {
        let mut state = self.state.borrow_mut();
        state.account_refused = true;
        state.retry_at = None;
        state.problem = Some(format!("Last.fm turned down the app's API account: {}", error.describe()));
    }

    /// Waits for the network thread's replies until nothing is on its way
    /// (or `timeout`), handling them.
    #[cfg(test)]
    fn settle(&self, timeout: Duration) {
        let deadline = Instant::now() + timeout;
        loop {
            self.poll();
            let waiting = {
                let state = self.state.borrow();
                state.in_flight > 0 || state.sending || state.connecting.as_ref().is_some_and(|c| c.checking)
            };
            if !waiting || Instant::now() > deadline {
                return;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};

    /// A request's form.
    type Form = Vec<(String, String)>;

    /// Last.fm, made up: answers each request with the next reply given
    /// (the last one again once they run out), and keeps what was asked.
    #[derive(Clone, Default)]
    struct FakeLastFm {
        asked: Arc<Mutex<Vec<Form>>>,
        replies: Arc<Mutex<Vec<Result<String, String>>>>,
    }

    impl FakeLastFm {
        fn replying(replies: &[Result<&str, &str>]) -> Self {
            let fake = Self::default();
            fake.reply(replies);
            fake
        }

        fn reply(&self, replies: &[Result<&str, &str>]) {
            *self.replies.lock().unwrap() =
                replies.iter().map(|r| r.map(str::to_string).map_err(str::to_string)).collect();
        }

        fn asked(&self) -> Vec<Vec<(String, String)>> {
            self.asked.lock().unwrap().clone()
        }

        fn methods(&self) -> Vec<String> {
            self.asked().iter().map(|form| param(form, "method").unwrap_or_default()).collect()
        }
    }

    impl Transport for FakeLastFm {
        fn post(&self, form: &[(String, String)]) -> Result<String, String> {
            self.asked.lock().unwrap().push(form.to_vec());
            let mut replies = self.replies.lock().unwrap();
            if replies.len() > 1 {
                replies.remove(0)
            } else {
                replies.first().cloned().unwrap_or(Ok("{}".into()))
            }
        }
    }

    fn param(form: &[(String, String)], name: &str) -> Option<String> {
        form.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone())
    }

    const OK: &str = r#"{"scrobbles":{"@attr":{"accepted":1,"ignored":0}}}"#;

    struct Setup {
        lastfm: Rc<LastFm>,
        fake: FakeLastFm,
        store: Rc<Store>,
        settings: Rc<RefCell<Settings>>,
        opened: Rc<RefCell<Vec<String>>>,
    }

    fn setup(fake: FakeLastFm, connected: bool) -> Setup {
        let store = Rc::new(Store::open_in_memory().unwrap());
        let mut settings = Settings { lastfm_api_key: "KEY".into(), lastfm_api_secret: "SECRET".into(), ..Settings::default() };
        if connected {
            settings.lastfm_user = "listener".into();
            settings.lastfm_session = "SESSION".into();
        }
        let settings = Rc::new(RefCell::new(settings));
        let opened = Rc::new(RefCell::new(Vec::new()));
        let opened_by = opened.clone();
        let lastfm = LastFm::new(
            store.clone(),
            settings.clone(),
            Box::new(fake.clone()),
            Box::new(move |url| opened_by.borrow_mut().push(url.to_string())),
        );
        Setup { lastfm, fake, store, settings, opened }
    }

    fn song(title: &str, artist: &str, seconds: u64) -> engine::Track {
        let mut track = engine::Track { path: format!("/m/{title}.flac").into(), metadata: Default::default() };
        track.metadata.title = title.into();
        track.metadata.artist = artist.into();
        track.metadata.album = "An Album".into();
        track.metadata.album_artist = artist.into();
        track.metadata.track_number = Some(3);
        track.metadata.duration = Duration::from_secs(seconds);
        track
    }

    fn play(title: &str, at: i64) -> Option<Scrobble> {
        Scrobble::of(&song(title, "Band", 200), at)
    }

    #[test]
    fn requests_are_signed_as_lastfm_documents() {
        // Last.fm's own example: api_key, method, token, then the secret.
        let params = vec![
            ("method".to_string(), "auth.getSession".to_string()),
            ("api_key".to_string(), "xxxxxxxxxx".to_string()),
            ("token".to_string(), "yyyyyy".to_string()),
            ("format".to_string(), "json".to_string()),
        ];
        let expected = {
            use md5::{Digest, Md5};
            let digest = Md5::digest(b"api_keyxxxxxxxxxxmethodauth.getSessiontokenyyyyyyilovecher");
            digest.iter().map(|b| format!("{b:02x}")).collect::<String>()
        };
        assert_eq!(signature(&params, "ilovecher"), expected);
        // MD5 itself, against RFC 1321's test vector.
        assert_eq!(signature(&[], "abc"), "900150983cd24fb0d6963f7d28e17f72");
        // Batches sort `artist[0]` and `artist[10]` by bytes, as Last.fm does.
        let batch = vec![("b[10]".to_string(), "x".to_string()), ("b[0]".to_string(), "y".to_string())];
        assert_eq!(signature(&batch, ""), signature(&[("b[0]".into(), "y".into()), ("b[10]".into(), "x".into())], ""));
    }

    #[test]
    fn only_songs_lastfm_takes_are_scrobbled() {
        let ok = Scrobble::of(&song("Night Train", "Mira Vale", 200), 1_700_000_000).unwrap();
        assert_eq!(ok.artist, "Mira Vale");
        assert_eq!(ok.seconds, Some(200));
        assert_eq!(Scrobble::of(&song("Short", "Band", 30), 0), None, "30 s or less");
        assert_eq!(Scrobble::of(&song("", "Band", 200), 0), None, "no title");
        let mut compilation = song("Track", "", 200);
        compilation.metadata.album_artist = "Various".into();
        assert_eq!(Scrobble::of(&compilation, 0).unwrap().artist, "Various", "the album artist when there's no artist");
        compilation.metadata.album_artist.clear();
        assert_eq!(Scrobble::of(&compilation, 0), None, "no artist at all");

        // Its parameters: the album artist only when it's someone else.
        let params = ok.params("[0]", true);
        assert!(params.contains(&("timestamp[0]".into(), "1700000000".into())));
        assert!(params.contains(&("trackNumber[0]".into(), "3".into())));
        assert!(!params.iter().any(|(n, _)| n == "albumArtist[0]"));
        let mut guest = ok.clone();
        guest.album_artist = "Various".into();
        assert!(guest.params("", false).contains(&("albumArtist".into(), "Various".into())));
        assert!(!guest.params("", false).iter().any(|(n, _)| n == "timestamp"), "now playing has no time");
    }

    #[test]
    fn connecting_opens_lastfm_and_waits_until_the_user_allows_it() {
        let fake = FakeLastFm::replying(&[
            Ok(r#"{"token":"TOKEN"}"#),
            Ok(r#"{"error":14,"message":"This token has not been authorized"}"#),
            Ok(r#"{"session":{"name":"listener","key":"SESSION","subscriber":0}}"#),
        ]);
        let s = setup(fake, false);
        let shown = Rc::new(RefCell::new(Vec::new()));
        let shown_by = shown.clone();
        s.lastfm.on_status(move |status| shown_by.borrow_mut().push(status.clone()));
        assert_eq!(s.lastfm.status().text, "Not connected.");

        s.lastfm.connect();
        assert!(s.lastfm.status().connecting);
        s.lastfm.settle(Duration::from_secs(5));
        assert_eq!(*s.opened.borrow(), ["https://www.last.fm/api/auth/?api_key=KEY&token=TOKEN"]);
        // Asked again every few seconds until allowed.
        for _ in 0..2 {
            s.lastfm.state.borrow_mut().connecting.as_mut().unwrap().next_check = Instant::now();
            s.lastfm.settle(Duration::from_secs(5));
        }
        let status = s.lastfm.status();
        assert!(status.connected && !status.connecting, "{status:?}");
        assert_eq!(status.text, "Connected as listener.");
        assert_eq!(s.settings.borrow().lastfm_session, "SESSION");
        assert_eq!(Settings::load(&s.store).lastfm_user, "listener", "saved");
        assert_eq!(s.fake.methods(), ["auth.getToken", "auth.getSession", "auth.getSession"]);
        let session = &s.fake.asked()[1];
        assert_eq!(param(session, "token").as_deref(), Some("TOKEN"));
        assert_eq!(param(session, "api_key").as_deref(), Some("KEY"));
        assert_eq!(param(session, "format").as_deref(), Some("json"));
        let sig = param(session, "api_sig").unwrap();
        let unsigned: Vec<_> = session.iter().filter(|(n, _)| n != "api_sig").cloned().collect();
        assert_eq!(sig, signature(&unsigned, "SECRET"));
        assert!(shown.borrow().iter().any(|s| s.connecting), "the waiting was shown");
    }

    #[test]
    fn a_refused_connection_says_why_and_can_be_tried_again() {
        let s = setup(FakeLastFm::replying(&[Ok(r#"{"error":10,"message":"Invalid API key"}"#)]), false);
        s.lastfm.connect();
        s.lastfm.settle(Duration::from_secs(5));
        let status = s.lastfm.status();
        assert!(!status.connecting && !status.connected);
        assert_eq!(status.text, "Couldn't connect to Last.fm: Invalid API key (error 10)");
        assert!(s.opened.borrow().is_empty());
        s.fake.reply(&[Ok(r#"{"token":"T"}"#)]);
        s.lastfm.connect();
        s.lastfm.settle(Duration::from_secs(5));
        assert_eq!(s.opened.borrow().len(), 1);
        s.lastfm.cancel();
        assert_eq!(s.lastfm.status().text, "Not connected.");
    }

    #[test]
    fn nothing_is_sent_or_kept_while_not_connected() {
        let s = setup(FakeLastFm::replying(&[Ok(OK)]), false);
        s.lastfm.now_playing(play("A", 1));
        s.lastfm.played(play("A", 1));
        s.lastfm.settle(Duration::from_secs(1));
        assert!(s.fake.asked().is_empty());
        assert_eq!(s.store.queued_scrobble_count(), 0);
    }

    #[test]
    fn plays_are_scrobbled_and_now_playing_shown() {
        let s = setup(FakeLastFm::replying(&[Ok(OK)]), true);
        s.lastfm.now_playing(play("A", 100));
        s.lastfm.played(play("A", 100));
        s.lastfm.played(None);
        s.lastfm.settle(Duration::from_secs(5));
        assert_eq!(s.fake.methods(), ["track.updateNowPlaying", "track.scrobble"]);
        let scrobble = &s.fake.asked()[1];
        assert_eq!(param(scrobble, "artist[0]").as_deref(), Some("Band"));
        assert_eq!(param(scrobble, "track[0]").as_deref(), Some("A"));
        assert_eq!(param(scrobble, "timestamp[0]").as_deref(), Some("100"));
        assert_eq!(param(scrobble, "sk").as_deref(), Some("SESSION"));
        assert_eq!(s.store.queued_scrobble_count(), 0, "sent: forgotten");
        assert_eq!(s.lastfm.status().text, "Connected as listener.");
    }

    #[test]
    fn plays_made_offline_wait_and_are_sent_in_batches_once_lastfm_answers() {
        let s = setup(FakeLastFm::replying(&[Err("couldn't reach Last.fm: no network")]), true);
        for i in 0..(BATCH as i64 + 5) {
            s.store.queue_scrobble(&play(&format!("Song {i}"), 1000 + i).unwrap());
        }
        s.lastfm.played(play("Last", 5000));
        s.lastfm.settle(Duration::from_secs(5));
        assert_eq!(s.store.queued_scrobble_count(), BATCH + 6, "kept");
        let status = s.lastfm.status();
        assert!(status.text.contains("56 plays waiting to be sent"), "{}", status.text);
        assert!(status.text.contains("can't be reached"), "{}", status.text);
        assert!(s.lastfm.busy(), "waiting to try again");
        // Not before the wait is over.
        s.lastfm.poll();
        assert_eq!(s.fake.asked().len(), 1);

        // Back online, and the wait over: everything sent, the oldest first.
        s.fake.reply(&[Ok(OK)]);
        s.lastfm.state.borrow_mut().retry_at = Some(Instant::now());
        s.lastfm.settle(Duration::from_secs(5));
        s.lastfm.settle(Duration::from_secs(5));
        assert_eq!(s.store.queued_scrobble_count(), 0);
        let asked = s.fake.asked();
        let first = &asked[1];
        assert_eq!(param(first, "track[0]").as_deref(), Some("Song 0"));
        assert_eq!(param(first, &format!("track[{}]", BATCH - 1)).as_deref(), Some(&*format!("Song {}", BATCH - 1)));
        assert_eq!(param(first, &format!("track[{BATCH}]")), None, "at most 50 at a time");
        assert_eq!(param(&asked[2], "track[5]").as_deref(), Some("Last"));
        assert_eq!(s.lastfm.status().text, "Connected as listener.");
        assert!(!s.lastfm.busy());
    }

    #[test]
    fn waits_get_longer_while_lastfm_stays_away() {
        let s = setup(FakeLastFm::replying(&[Ok(r#"{"error":16,"message":"Service temporarily unavailable"}"#)]), true);
        s.lastfm.played(play("A", 1));
        s.lastfm.settle(Duration::from_secs(5));
        assert_eq!(s.lastfm.state.borrow().backoff, Some(FIRST_RETRY));
        for expected in [FIRST_RETRY * 2, FIRST_RETRY * 4] {
            s.lastfm.state.borrow_mut().retry_at = Some(Instant::now());
            s.lastfm.settle(Duration::from_secs(5));
            assert_eq!(s.lastfm.state.borrow().backoff, Some(expected));
        }
        s.lastfm.state.borrow_mut().backoff = Some(MAX_RETRY);
        s.lastfm.state.borrow_mut().retry_at = Some(Instant::now());
        s.lastfm.settle(Duration::from_secs(5));
        assert_eq!(s.lastfm.state.borrow().backoff, Some(MAX_RETRY), "half an hour at most");
        assert_eq!(s.store.queued_scrobble_count(), 1);
    }

    #[test]
    fn plays_lastfm_turns_down_dont_hold_up_the_rest() {
        let s = setup(FakeLastFm::replying(&[Ok(r#"{"error":6,"message":"Invalid parameters"}"#), Ok(OK)]), true);
        s.lastfm.played(play("Bad", 1));
        s.lastfm.settle(Duration::from_secs(5));
        assert_eq!(s.store.queued_scrobble_count(), 0, "dropped");
        s.lastfm.played(play("Good", 2));
        s.lastfm.settle(Duration::from_secs(5));
        assert_eq!(s.fake.methods(), ["track.scrobble", "track.scrobble"]);
    }

    #[test]
    fn permission_taken_back_on_lastfm_disconnects_but_keeps_the_plays() {
        let s = setup(FakeLastFm::replying(&[Ok(r#"{"error":9,"message":"Invalid session key"}"#)]), true);
        s.lastfm.played(play("A", 1));
        s.lastfm.settle(Duration::from_secs(5));
        let status = s.lastfm.status();
        assert!(!status.connected);
        assert!(status.text.contains("no longer accepts"), "{}", status.text);
        assert_eq!(s.store.queued_scrobble_count(), 1, "kept for a new connection");
        assert!(Settings::load(&s.store).lastfm_session.is_empty(), "saved");
        // Not connected: new plays aren't kept.
        s.lastfm.played(play("B", 2));
        assert_eq!(s.store.queued_scrobble_count(), 1);
    }

    #[test]
    fn a_refused_api_account_stops_sending_until_it_changes() {
        let s = setup(FakeLastFm::replying(&[Ok(r#"{"error":26,"message":"Suspended API key"}"#)]), true);
        s.lastfm.played(play("A", 1));
        s.lastfm.settle(Duration::from_secs(5));
        assert!(s.lastfm.status().text.contains("turned down the app's API account"));
        s.lastfm.played(play("B", 2));
        s.lastfm.now_playing(play("B", 2));
        s.lastfm.settle(Duration::from_secs(1));
        assert_eq!(s.fake.asked().len(), 1, "nothing more sent");
        assert!(!s.lastfm.busy(), "and nothing to wait for");
        s.fake.reply(&[Ok(OK)]);
        s.lastfm.account_changed();
        s.lastfm.poll();
        s.lastfm.settle(Duration::from_secs(5));
        assert_eq!(s.store.queued_scrobble_count(), 0);
    }

    #[test]
    fn disconnecting_forgets_the_account_and_its_waiting_plays_only() {
        let s = setup(FakeLastFm::replying(&[Err("offline")]), true);
        s.lastfm.played(play("A", 1));
        s.lastfm.settle(Duration::from_secs(5));
        s.store.record_play(std::path::Path::new("/m/A.flac"), 1);
        s.lastfm.disconnect();
        assert_eq!(s.store.queued_scrobble_count(), 0);
        assert_eq!(s.lastfm.status().text, "Not connected.");
        assert!(Settings::load(&s.store).lastfm_user.is_empty());
        assert!(s.store.play_stats(std::path::Path::new("/m/A.flac")).is_some(), "the app's own counts untouched");
    }

    #[test]
    fn an_answer_that_isnt_lastfms_is_tried_again() {
        assert!(parse("<html>502 Bad Gateway</html>").unwrap_err().is_temporary());
        assert_eq!(
            parse(r#"{"error":4,"message":"Invalid token"}"#).unwrap_err(),
            ApiError::Service { code: 4, message: "Invalid token".into() }
        );
        assert!(parse(r#"{"token":"x"}"#).is_ok());
    }

    #[test]
    fn without_an_api_account_it_says_so() {
        let s = setup(FakeLastFm::default(), false);
        s.settings.borrow_mut().lastfm_api_key.clear();
        if has_built_in_account() {
            return;
        }
        let status = s.lastfm.status();
        assert!(status.needs_account);
        assert!(status.text.contains("without a Last.fm API account"), "{}", status.text);
        s.lastfm.connect();
        assert!(!s.lastfm.status().connecting);
        assert!(s.fake.asked().is_empty());
    }
}
