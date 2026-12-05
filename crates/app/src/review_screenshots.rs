//! Screenshots of the year in review, from made-up listening, drawn without
//! a screen (Slint's software renderer, on a clock of its own) into
//! `screenshots/` at the repository's root -- which git ignores. Not run
//! with the other tests; run it by itself:
//!
//! ```sh
//! cargo test -p app review_screenshots -- --ignored --nocapture
//! ```

use crate::stats::Play;
use crate::store::Store;
use chrono::{Local, TimeZone};
use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::Rgb8Pixel;
use slint::platform::{Platform, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, PhysicalSize, PlatformError};
use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

const WIDTH: u32 = 1100;
const HEIGHT: u32 = 820;

thread_local! {
    /// The time Slint's animations go by: moved on by hand.
    static CLOCK: Cell<Duration> = const { Cell::new(Duration::ZERO) };
}

struct Headless {
    window: Rc<MinimalSoftwareWindow>,
}

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        Ok(self.window.clone())
    }
    fn duration_since_start(&self) -> Duration {
        CLOCK.with(Cell::get)
    }
}

/// A small, steady random number source: the same listening every run.
struct Dice(u64);

impl Dice {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    /// An index into `weights`, likelier the heavier.
    fn weighted(&mut self, weights: &[u64]) -> usize {
        let mut roll = self.below(weights.iter().sum());
        for (i, &w) in weights.iter().enumerate() {
            if roll < w {
                return i;
            }
            roll -= w;
        }
        weights.len() - 1
    }
}

/// A made-up artist: name, genre, songs (title, album).
type Artist = (&'static str, &'static str, &'static [(&'static str, &'static str)]);
const ARTISTS: &[Artist] = &[
    ("Neon Harbor", "Synthwave", &[("Midnight Arcade", "Afterglow City"), ("Chrome Tides", "Afterglow City"), ("Static Hearts", "Signal Lost")]),
    ("The Velvet Static", "Indie Rock", &[("Paper Satellites", "Low Orbit"), ("Basement Summer", "Low Orbit"), ("Hum", "Hum EP")]),
    ("Mira Solano", "Pop", &[("Gold in the Gutter", "Bloom"), ("Slow Motion Fireworks", "Bloom"), ("Cassette", "Bloom")]),
    ("Kettle & Crow", "Folk", &[("Rain on the Long Road", "Hedgerow"), ("Ember Waltz", "Hedgerow")]),
    ("DJ Lumen", "House", &[("Strobe Theory", "Night Shift"), ("4AM Glow", "Night Shift"), ("Warehouse Prayer", "Night Shift")]),
    ("Orchid Machine", "Electronic; Ambient", &[("Glass Garden", "Terrarium"), ("Photosynth", "Terrarium")]),
    ("Bastian Reyes", "Jazz", &[("Blue Hour Shuffle", "Late Set"), ("Smoke Rings", "Late Set")]),
    ("Halcyon Youth", "Pop Punk", &[("Skinned Knees", "Curfew"), ("Detention Anthem", "Curfew")]),
    ("Sable", "Hip Hop", &[("Concrete Psalms", "Northside Tapes"), ("Overtime", "Northside Tapes")]),
    ("Lake Alder", "Lo-Fi", &[("Window Seat", "Study Hall"), ("Tea Gone Cold", "Study Hall")]),
    ("Paper Comets", "Dream Pop", &[("Satellite Sigh", "Glowworm"), ("Velour", "Glowworm")]),
    ("Juno Varga", "R&B", &[("Honey Static", "Slow Burn"), ("Late Checkout", "Slow Burn")]),
];

/// A year of made-up plays into `store`, up to `until` (Unix seconds).
fn listen(store: &Store, year: i32, until: i64, dice: &mut Dice, artist_weights: &[u64]) {
    // Busier some months than others, and at some hours.
    let month_weights = [6, 5, 7, 8, 9, 7, 12, 10, 8, 9, 11, 13];
    let hour_weights = [6, 4, 2, 1, 1, 1, 2, 4, 6, 5, 4, 4, 5, 5, 4, 5, 6, 8, 10, 12, 13, 14, 12, 9];
    for _ in 0..2600 {
        let month = dice.weighted(&month_weights) as u32 + 1;
        let day = dice.below(28) as u32 + 1;
        let hour = dice.weighted(&hour_weights) as u32;
        let Some(when) = Local.with_ymd_and_hms(year, month, day, hour, dice.below(60) as u32, 0).single() else { continue };
        let at = when.timestamp();
        if at >= until {
            continue;
        }
        let (artist, genre, songs) = ARTISTS[dice.weighted(artist_weights)];
        // The first song of an artist plays most.
        let song_weights: Vec<u64> = (0..songs.len() as u64).map(|i| 6 / (i + 1) + 1).collect();
        let (title, album) = songs[dice.weighted(&song_weights)];
        store.log_play(&Play {
            played_at: at,
            path: format!("/music/{artist}/{album}/{title}.flac"),
            title: title.into(),
            artist: artist.into(),
            album: album.into(),
            genre: genre.into(),
            seconds: 150 + dice.below(120) as i64,
        });
    }
    // One clear busiest day.
    let Some(day) = Local.with_ymd_and_hms(year, 7, 14, 10, 0, 0).single() else { return };
    if day.timestamp() < until {
        for minute in 0..48 {
            store.log_play(&Play {
                played_at: day.timestamp() + minute * 240,
                path: "/music/Neon Harbor/Afterglow City/Midnight Arcade.flac".into(),
                title: "Midnight Arcade".into(),
                artist: "Neon Harbor".into(),
                album: "Afterglow City".into(),
                genre: "Synthwave".into(),
                seconds: 214,
            });
        }
    }
}

fn advance(window: &MinimalSoftwareWindow, by: Duration) {
    // In small steps, as frames would come.
    let step = Duration::from_millis(50);
    let mut gone = Duration::ZERO;
    while gone < by {
        CLOCK.with(|clock| clock.set(clock.get() + step));
        slint::platform::update_timers_and_animations();
        window.request_redraw();
        let _ = window.draw_if_needed(|_| {});
        gone += step;
    }
}

fn render(window: &MinimalSoftwareWindow) -> image::RgbImage {
    let mut buffer = vec![Rgb8Pixel::new(0, 0, 0); (WIDTH * HEIGHT) as usize];
    window.request_redraw();
    window.draw_if_needed(|renderer| {
        renderer.render(&mut buffer, WIDTH as usize);
    });
    let bytes: Vec<u8> = buffer.iter().flat_map(|p| [p.r, p.g, p.b]).collect();
    image::RgbImage::from_raw(WIDTH, HEIGHT, bytes).expect("a full buffer")
}

fn click(window: &MinimalSoftwareWindow, x: f32, y: f32) {
    let position = LogicalPosition::new(x, y);
    window.dispatch_event(WindowEvent::PointerMoved { position });
    window.dispatch_event(WindowEvent::PointerPressed { position, button: PointerEventButton::Left });
    window.dispatch_event(WindowEvent::PointerReleased { position, button: PointerEventButton::Left });
}

const SLIDES: [&str; 11] = [
    "intro", "minutes", "first-song", "genres", "top-artist", "artist-race", "song-of-the-year", "top-songs", "listening-clock",
    "months", "summary",
];

#[test]
#[ignore = "makes screenshots; run by itself (see the module's comment)"]
fn review_screenshots() {
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless { window: window.clone() })).expect("no platform set yet");
    window.set_size(PhysicalSize::new(WIDTH, HEIGHT));

    // Two years of listening, the second up to today, 5 December 2026.
    let store = Store::open_in_memory().unwrap();
    let mut dice = Dice(5000);
    let today = Local.with_ymd_and_hms(2026, 12, 5, 12, 0, 0).unwrap();
    listen(&store, 2025, i64::MAX, &mut dice, &[9, 14, 6, 8, 3, 5, 2, 7, 4, 6, 0, 0]);
    listen(&store, 2026, today.timestamp(), &mut dice, &[16, 7, 11, 4, 9, 5, 3, 2, 6, 5, 4, 3]);
    // What View > Year in Review offers on that day.
    let years = crate::stats::review_years(today.timestamp(), &store.play_years(), &Local);
    assert_eq!(years, [2026, 2025]);
    println!("View > Year in Review offers: {years:?}");

    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../screenshots");
    std::fs::create_dir_all(&dir).unwrap();
    let main = ui::MainWindow::new().unwrap();
    main.set_review_years(slint::ModelRc::from(Rc::new(slint::VecModel::from(years.clone()))));
    main.show().unwrap();

    for year in years {
        let review = crate::stats_view::year_review(&store, year);
        assert!(review.top_song != "Nothing yet");
        main.set_year_review(review);
        main.set_modal("".into());
        advance(&window, Duration::from_millis(100));
        main.set_modal("year-review".into());
        for (i, name) in SLIDES.iter().enumerate() {
            if i > 0 {
                // On the card's right: the next slide.
                click(&window, WIDTH as f32 / 2.0 + 120.0, HEIGHT as f32 / 2.0);
            }
            // Long enough for everything on it to come in.
            advance(&window, Duration::from_millis(3200));
            let shot = render(&window);
            if i == 0 {
                shot.save(dir.join(format!("year-review-{year}-window.png"))).unwrap();
            }
            // The card itself, as it's centred.
            let (card_w, card_h) = (420, 720);
            let card = image::imageops::crop_imm(&shot, (WIDTH - card_w) / 2, (HEIGHT - card_h) / 2, card_w, card_h).to_image();
            let file = dir.join(format!("year-review-{year}-{:02}-{name}.png", i + 1));
            card.save(&file).unwrap();
            println!("saved {}", file.display());
        }
    }
}
