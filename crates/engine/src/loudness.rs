//! Even loudness across songs ("ReplayGain"): how much each song is turned
//! up or down so they all sound about as loud.
//!
//! A song's loudness comes from its ReplayGain tags when it has them
//! (written by foobar2000, beets, MusicBrainz Picard, ...), and otherwise
//! from measuring it ([`measure`], ITU-R BS.1770 / EBU R128, the method
//! ReplayGain 2.0 uses), which the app keeps so it's done once a song.
//! [`gain_factor`] turns that into the factor the samples are multiplied by,
//! never so far up that the song would clip.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::cue::TrackDecoder;
use crate::Decoder;

/// What songs are evened out by.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LoudnessMode {
    /// Played as they are.
    Off,
    /// Each song brought to the same loudness.
    #[default]
    Track,
    /// Each album brought to the same loudness, its songs kept as loud as
    /// each other as on the album (a quiet intro stays quiet). A song with
    /// no album gain is evened out as in `Track`.
    Album,
}

/// The loudness every song is brought to, in LUFS: ReplayGain 2.0's.
pub const REFERENCE_LUFS: f32 = -18.0;

/// The most a song is turned up or down, in dB: a measurement this far off
/// (near-silence, a test tone) isn't followed all the way.
const MAX_GAIN_DB: f32 = 15.0;

/// A song's ReplayGain tags: gains in dB, peaks as sample values (1.0 is
/// full scale).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ReplayGainTags {
    /// `REPLAYGAIN_TRACK_GAIN`.
    pub track_gain: Option<f32>,
    /// `REPLAYGAIN_TRACK_PEAK`.
    pub track_peak: Option<f32>,
    /// `REPLAYGAIN_ALBUM_GAIN`.
    pub album_gain: Option<f32>,
    /// `REPLAYGAIN_ALBUM_PEAK`.
    pub album_peak: Option<f32>,
}

/// A song's loudness as measured by [`measure`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MeasuredLoudness {
    /// Integrated loudness, in LUFS.
    pub lufs: f32,
    /// The highest sample, 1.0 being full scale.
    pub peak: f32,
}

/// Reads `path`'s ReplayGain tags (all `None` when it has none, or can't
/// be read). A CUE song's are its sheet's, as written there.
pub fn read_replaygain(path: &Path) -> ReplayGainTags {
    if crate::cue::cue_track(path).is_some() {
        return crate::cue::find_cue_track(path)
            .map(|(sheet, track)| ReplayGainTags {
                track_gain: track.track_gain,
                track_peak: track.track_peak,
                album_gain: sheet.album_gain,
                album_peak: sheet.album_peak,
            })
            .unwrap_or_default();
    }
    lofty::read_from_path(path).map(|file| replaygain_of(&file)).unwrap_or_default()
}

/// The ReplayGain tags of a file already read: from whichever of its tags
/// has each (an MP3 can carry them in its APE tag rather than its ID3v2).
pub(crate) fn replaygain_of(file: &lofty::file::TaggedFile) -> ReplayGainTags {
    use lofty::file::TaggedFileExt;
    use lofty::tag::ItemKey;
    let value = |key: ItemKey| {
        file.tags().iter().find_map(|tag| tag.get_string(key).and_then(parse_number))
    };
    ReplayGainTags {
        track_gain: value(ItemKey::ReplayGainTrackGain),
        track_peak: value(ItemKey::ReplayGainTrackPeak),
        album_gain: value(ItemKey::ReplayGainAlbumGain),
        album_peak: value(ItemKey::ReplayGainAlbumPeak),
    }
}

/// A song's measured loudness, with what its file was when it was measured:
/// a file changed since (re-encoded, replaced) is measured again.
#[derive(Debug, Clone, PartialEq)]
pub struct KnownLoudness {
    /// The song's file.
    pub path: PathBuf,
    /// What it measured.
    pub loudness: MeasuredLoudness,
    /// See [`FileStamp`].
    pub stamp: FileStamp,
}

/// What tells a file apart from the one it was when it was measured: its
/// size and when it last changed (nanoseconds since 1970).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileStamp {
    /// In bytes.
    pub size: u64,
    /// Nanoseconds since 1970.
    pub modified: i64,
}

impl FileStamp {
    /// `path`'s, now; `None` if it can't be read. A CUE song's is its audio
    /// file's, changed when either that or its sheet last did (the sheet
    /// says where in the file the song is).
    pub fn of(path: &Path) -> Option<Self> {
        if let Some((sheet, _)) = crate::cue::cue_track(path) {
            let (_, track) = crate::cue::find_cue_track(path)?;
            let audio = Self::of(&track.file)?;
            let sheet = Self::of(&sheet)?;
            return Some(Self { size: audio.size, modified: audio.modified.max(sheet.modified) });
        }
        let metadata = std::fs::metadata(path).ok()?;
        let modified = metadata.modified().ok()?;
        let nanos = match modified.duration_since(std::time::UNIX_EPOCH) {
            Ok(after) => i64::try_from(after.as_nanos()).ok()?,
            Err(before) => -i64::try_from(before.duration().as_nanos()).ok()?,
        };
        Some(Self { size: metadata.len(), modified: nanos })
    }
}

impl LoudnessMode {
    /// Its name in the settings.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Track => "track",
            Self::Album => "album",
        }
    }

    /// The mode named `name` in the settings; `None` for an unknown name.
    pub fn from_name(name: &str) -> Option<Self> {
        [Self::Off, Self::Track, Self::Album].into_iter().find(|mode| mode.as_str() == name)
    }
}

/// "-6.52 dB", "+1.2 dB", "0.988" -> the number; `None` for anything else.
fn parse_number(text: &str) -> Option<f32> {
    let text = text.trim();
    let number = text.strip_suffix("dB").or_else(|| text.strip_suffix("db")).unwrap_or(text).trim();
    number.parse::<f32>().ok().filter(|n| n.is_finite())
}

/// The factor `mode` multiplies a song's samples by: from its tags, else
/// its measurement, else 1 (nothing known). Turned up no further than its
/// peak allows, so it doesn't clip.
pub fn gain_factor(mode: LoudnessMode, tags: &ReplayGainTags, measured: Option<&MeasuredLoudness>) -> f32 {
    let (gain_db, peak) = match mode {
        LoudnessMode::Off => return 1.0,
        LoudnessMode::Album if tags.album_gain.is_some() => (tags.album_gain, tags.album_peak.or(tags.track_peak)),
        LoudnessMode::Album | LoudnessMode::Track => match (tags.track_gain, measured) {
            (Some(gain), _) => (Some(gain), tags.track_peak),
            (None, Some(measured)) => (Some(REFERENCE_LUFS - measured.lufs), Some(measured.peak)),
            (None, None) => (None, None),
        },
    };
    let Some(gain_db) = gain_db.filter(|g| g.is_finite()) else {
        return 1.0;
    };
    let factor = 10f32.powf(gain_db.clamp(-MAX_GAIN_DB, MAX_GAIN_DB) / 20.0);
    match peak.filter(|p| p.is_finite() && *p > 0.0) {
        // Up only as far as the loudest sample stays at full scale.
        Some(peak) if factor * peak > 1.0 => (1.0 / peak).max(factor.min(1.0)),
        _ => factor,
    }
}

/// How long a change of level mid-song takes (a setting changed, a
/// measurement come in): long enough not to click, short enough to be done
/// before it's noticed.
const GLIDE_SECONDS: f32 = 0.3;

/// The pipeline's loudness stage: multiplies the samples by the song's
/// factor, gliding to a new one rather than jumping.
#[derive(Debug)]
pub(crate) struct LoudnessStage {
    factor: f32,
    target: f32,
    /// Change a frame while gliding, and frames to go.
    step: f32,
    frames_left: u32,
    rate: u32,
}

impl LoudnessStage {
    pub(crate) fn new() -> Self {
        Self { factor: 1.0, target: 1.0, step: 0.0, frames_left: 0, rate: 44_100 }
    }

    /// The factor from now on: at once (a new song, before it's heard), or
    /// gliding to it.
    pub(crate) fn set(&mut self, factor: f32, glide: bool) {
        if !factor.is_finite() || factor < 0.0 {
            return;
        }
        self.target = factor;
        let frames = (GLIDE_SECONDS * self.rate as f32).round().max(1.0);
        if glide && factor != self.factor {
            self.step = (factor - self.factor) / frames;
            self.frames_left = frames as u32;
        } else {
            self.factor = factor;
            self.frames_left = 0;
        }
    }

    pub(crate) fn set_rate(&mut self, rate: u32) {
        self.rate = rate.max(1);
    }

    pub(crate) fn process(&mut self, samples: &mut [f32], channels: u16) {
        if self.frames_left == 0 {
            if self.factor != 1.0 {
                samples.iter_mut().for_each(|sample| *sample *= self.factor);
            }
            return;
        }
        for frame in samples.chunks_mut(usize::from(channels.max(1))) {
            if self.frames_left > 0 {
                self.frames_left -= 1;
                // The last step lands on it exactly, whatever the rounding.
                self.factor = if self.frames_left == 0 { self.target } else { self.factor + self.step };
            }
            frame.iter_mut().for_each(|sample| *sample *= self.factor);
        }
    }
}

/// Measures `path`'s loudness: its whole length, decoded. `None` if it
/// can't be decoded, is silent, or `cancel` is set while it's at it.
pub fn measure(path: &Path, cancel: &AtomicBool) -> Option<MeasuredLoudness> {
    measure_blocks(path, cancel)?.finish()
}

/// ReplayGain tags for songs: each one's own gain and peak, and with
/// `as_album` the album's -- its songs' loudness taken together, as if
/// played as one, and the highest of their peaks -- the same for each. A
/// song that can't be decoded (or is silent) gets none (`None`), and
/// leaves the album's to the rest. `on_each` is called as each song is
/// done; `None` for all of them once `cancel` is set.
pub fn replaygain_for(
    paths: &[PathBuf],
    as_album: bool,
    cancel: &AtomicBool,
    mut on_each: impl FnMut(),
) -> Vec<Option<ReplayGainTags>> {
    let gain = |lufs: f32| (REFERENCE_LUFS - lufs).clamp(-MAX_TAG_GAIN_DB, MAX_TAG_GAIN_DB);
    let mut meters = Vec::with_capacity(paths.len());
    for path in paths {
        let meter = measure_blocks(path, cancel);
        if cancel.load(Ordering::Relaxed) {
            return vec![None; paths.len()];
        }
        meters.push(meter);
        on_each();
    }
    let album = as_album
        .then(|| {
            let blocks: Vec<f64> = meters.iter().flatten().flat_map(|m| m.blocks.iter().copied()).collect();
            let peak = meters.iter().flatten().map(|m| m.peak).fold(0.0f32, f32::max);
            integrated(&blocks).map(|lufs| (gain(lufs as f32), peak))
        })
        .flatten();
    meters
        .into_iter()
        .map(|meter| {
            let own = meter?.finish()?;
            Some(ReplayGainTags {
                track_gain: Some(gain(own.lufs)),
                track_peak: Some(own.peak),
                album_gain: album.map(|(gain, _)| gain),
                album_peak: album.map(|(_, peak)| peak),
            })
        })
        .collect()
}

/// A gain as ReplayGain tags hold it: `-6.52 dB`.
pub(crate) fn gain_text(db: f32) -> String {
    format!("{db:.2} dB")
}

/// A peak as ReplayGain tags hold it: `0.988525`.
pub(crate) fn peak_text(peak: f32) -> String {
    format!("{peak:.6}")
}

/// The most gain written into a tag, in dB: what a player does with more
/// is its own business, but no real song is this far off.
const MAX_TAG_GAIN_DB: f32 = 51.0;

/// `path` decoded through a [`LoudnessMeter`], ready to be finished.
fn measure_blocks(path: &Path, cancel: &AtomicBool) -> Option<LoudnessMeter> {
    let mut decoder = TrackDecoder::new();
    let info = decoder.open(path).ok()?;
    let mut meter = LoudnessMeter::new(info.sample_rate, info.channels);
    let mut buffer = vec![0.0f32; 4096 * info.channels.max(1) as usize];
    loop {
        if cancel.load(Ordering::Relaxed) {
            return None;
        }
        match decoder.next_frame(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(written) => meter.push(&buffer[..written]),
        }
    }
    Some(meter)
}

/// BS.1770's integrated loudness of blocks' mean squares, in LUFS: gated
/// at -70 LUFS, then 10 LU under the loudness of what's left. `None` when
/// nothing is above the gates (silence).
fn integrated(blocks: &[f64]) -> Option<f64> {
    let loudness = |power: f64| -0.691 + 10.0 * power.log10();
    let mean = |blocks: &mut dyn Iterator<Item = f64>| {
        let (sum, count) = blocks.fold((0.0, 0usize), |(s, n), p| (s + p, n + 1));
        (count > 0).then(|| sum / count as f64)
    };
    let audible = || blocks.iter().copied().filter(|&p| p > 0.0 && loudness(p) > -70.0);
    let relative_gate = loudness(mean(&mut audible())?) - 10.0;
    let power = mean(&mut audible().filter(|&p| loudness(p) > relative_gate))?;
    Some(loudness(power))
}

/// One biquad filter (direct form I), for the K-weighting.
#[derive(Clone, Copy)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    x: [f64; 2],
    y: [f64; 2],
}

impl Biquad {
    fn run(&mut self, input: f64) -> f64 {
        let output = self.b[0] * input + self.b[1] * self.x[0] + self.b[2] * self.x[1]
            - self.a[0] * self.y[0]
            - self.a[1] * self.y[1];
        self.x = [input, self.x[0]];
        self.y = [output, self.y[0]];
        output
    }
}

/// The two K-weighting filters of BS.1770 at `rate`: the head's high
/// shelf, then the high-pass ("RLB"). Worked out for any rate as libebur128
/// does, so 44.1 kHz matches the 48 kHz coefficients the standard lists.
fn k_weighting(rate: u32) -> [Biquad; 2] {
    let rate = f64::from(rate.max(1));
    let shelf = {
        let (f0, gain, q) = (1_681.974_450_955_533, 3.999_843_853_973_347, 0.707_175_236_955_419_6);
        let k = (std::f64::consts::PI * f0 / rate).tan();
        let vh = 10f64.powf(gain / 20.0);
        let vb = vh.powf(0.499_666_774_154_541_6);
        let a0 = 1.0 + k / q + k * k;
        Biquad {
            b: [(vh + vb * k / q + k * k) / a0, 2.0 * (k * k - vh) / a0, (vh - vb * k / q + k * k) / a0],
            a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
            x: [0.0; 2],
            y: [0.0; 2],
        }
    };
    let high_pass = {
        let (f0, q) = (38.135_470_876_024_44, 0.500_327_037_323_877_3);
        let k = (std::f64::consts::PI * f0 / rate).tan();
        let a0 = 1.0 + k / q + k * k;
        Biquad {
            b: [1.0, -2.0, 1.0],
            a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
            x: [0.0; 2],
            y: [0.0; 2],
        }
    };
    [shelf, high_pass]
}

/// BS.1770's integrated loudness, fed interleaved samples: K-weighted mean
/// squares over 400 ms blocks a quarter apart, gated at -70 LUFS and then
/// 10 LU under the loudness of what's left.
struct LoudnessMeter {
    channels: usize,
    filters: Vec<[Biquad; 2]>,
    weights: Vec<f64>,
    /// Frames in a 100 ms step.
    step: usize,
    /// The current step's weighted sum of squares, and how many frames
    /// are in it.
    sum: f64,
    frames: usize,
    /// The last four steps' sums: a block is four steps.
    steps: [f64; 4],
    steps_seen: usize,
    /// Each full block's mean square (channels weighted, summed).
    blocks: Vec<f64>,
    peak: f32,
}

impl LoudnessMeter {
    fn new(rate: u32, channels: u16) -> Self {
        let channels = usize::from(channels.max(1));
        // BS.1770's weights in the usual 5.1 order (L R C LFE Ls Rs): the
        // surrounds count a little more, the LFE not at all.
        let weights = (0..channels)
            .map(|c| match (channels, c) {
                (6.., 3) => 0.0,
                (6.., 4 | 5) => 1.41,
                _ => 1.0,
            })
            .collect();
        Self {
            channels,
            filters: vec![k_weighting(rate); channels],
            weights,
            step: (rate as usize / 10).max(1),
            sum: 0.0,
            frames: 0,
            steps: [0.0; 4],
            steps_seen: 0,
            blocks: Vec::new(),
            peak: 0.0,
        }
    }

    fn push(&mut self, samples: &[f32]) {
        for frame in samples.chunks_exact(self.channels) {
            for (c, &sample) in frame.iter().enumerate() {
                self.peak = self.peak.max(sample.abs());
                let [shelf, high_pass] = &mut self.filters[c];
                let weighted = high_pass.run(shelf.run(f64::from(sample)));
                self.sum += self.weights[c] * weighted * weighted;
            }
            self.frames += 1;
            if self.frames == self.step {
                self.steps.rotate_left(1);
                self.steps[3] = self.sum;
                self.steps_seen += 1;
                if self.steps_seen >= 4 {
                    self.blocks.push(self.steps.iter().sum::<f64>() / (4 * self.step) as f64);
                }
                self.sum = 0.0;
                self.frames = 0;
            }
        }
    }

    fn finish(self) -> Option<MeasuredLoudness> {
        Some(MeasuredLoudness { lufs: integrated(&self.blocks)? as f32, peak: self.peak })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, channels: u16, seconds: f32, amplitude: f32) -> Vec<f32> {
        let frames = (rate as f32 * seconds) as usize;
        let mut samples = Vec::with_capacity(frames * channels as usize);
        for i in 0..frames {
            let s = amplitude * (2.0 * std::f32::consts::PI * 997.0 * i as f32 / rate as f32).sin();
            samples.extend(std::iter::repeat_n(s, channels as usize));
        }
        samples
    }

    fn measured(rate: u32, channels: u16, samples: &[f32]) -> MeasuredLoudness {
        let mut meter = LoudnessMeter::new(rate, channels);
        for chunk in samples.chunks(4096 * channels as usize) {
            meter.push(chunk);
        }
        meter.finish().unwrap()
    }

    /// BS.1770's own check: a full-scale 997 Hz sine in one channel reads
    /// -3.01 LUFS; in both, 3 dB more; every halving of the amplitude, 6 dB
    /// less. At both of the usual rates.
    #[test]
    fn a_sine_measures_as_the_standard_says() {
        for rate in [44_100, 48_000] {
            let mono = measured(rate, 1, &sine(rate, 1, 5.0, 1.0));
            assert!((mono.lufs - -3.01).abs() < 0.05, "{rate} Hz mono: {}", mono.lufs);
            assert!((mono.peak - 1.0).abs() < 1e-3);
            let stereo = measured(rate, 2, &sine(rate, 2, 5.0, 0.5));
            assert!((stereo.lufs - (-3.01 + 3.01 - 6.02)).abs() < 0.05, "{rate} Hz stereo: {}", stereo.lufs);
            assert!((stereo.peak - 0.5).abs() < 1e-3);
        }
    }

    /// Silence between loud parts doesn't pull the loudness down: it's
    /// gated out. Silence alone has no loudness.
    #[test]
    fn silence_is_gated_out() {
        let rate = 48_000;
        let mut samples = sine(rate, 1, 3.0, 0.5);
        samples.extend(std::iter::repeat_n(0.0, rate as usize * 10));
        samples.extend(sine(rate, 1, 3.0, 0.5));
        let gated = measured(rate, 1, &samples);
        let alone = measured(rate, 1, &sine(rate, 1, 6.0, 0.5));
        // Ungated, 10 s of silence in 16 would read 4.3 dB lower; gated,
        // only the blocks straddling its edges count, a fraction of a dB.
        assert!((gated.lufs - alone.lufs).abs() < 0.5, "{} vs {}", gated.lufs, alone.lufs);

        let mut meter = LoudnessMeter::new(rate, 1);
        meter.push(&vec![0.0; rate as usize * 2]);
        assert_eq!(meter.finish(), None);
        // Too short for a single block.
        let mut meter = LoudnessMeter::new(rate, 1);
        meter.push(&sine(rate, 1, 0.2, 0.5));
        assert_eq!(meter.finish(), None);
    }

    #[test]
    fn the_stage_jumps_for_a_new_song_and_glides_mid_song() {
        let mut stage = LoudnessStage::new();
        stage.set_rate(1000);
        let mut ones = vec![1.0f32; 8];
        stage.process(&mut ones, 2);
        assert_eq!(ones, vec![1.0; 8], "1 leaves it as it is");

        stage.set(0.5, false);
        let mut ones = vec![1.0f32; 8];
        stage.process(&mut ones, 2);
        assert_eq!(ones, vec![0.5; 8], "at once");

        // Gliding back up: 0.3 s at 1000 Hz, 300 frames, both channels of
        // a frame alike, rising, and there at the end.
        stage.set(1.0, true);
        let mut ones = vec![1.0f32; 2 * 400];
        stage.process(&mut ones, 2);
        assert!(ones.chunks(2).all(|frame| frame[0] == frame[1]));
        assert!(ones.windows(2).all(|pair| pair[1] >= pair[0]));
        assert!(ones[0] > 0.5 && ones[0] < 0.51, "{}", ones[0]);
        assert_eq!(ones[2 * 299], 1.0);
        assert_eq!(ones[2 * 399], 1.0);

        // Down, across chunks.
        stage.set(0.25, true);
        let mut first = vec![1.0f32; 2 * 150];
        stage.process(&mut first, 2);
        let middle = first[2 * 149];
        assert!(middle < 1.0 && middle > 0.25, "{middle}");
        let mut rest = vec![1.0f32; 2 * 200];
        stage.process(&mut rest, 2);
        assert!(rest[0] < middle);
        assert_eq!(rest[2 * 199], 0.25);

        // Nonsense is ignored.
        stage.set(f32::NAN, false);
        stage.set(-1.0, true);
        let mut ones = vec![1.0f32; 2];
        stage.process(&mut ones, 2);
        assert_eq!(ones, vec![0.25; 2]);
    }

    #[test]
    fn modes_are_named_in_the_settings() {
        for mode in [LoudnessMode::Off, LoudnessMode::Track, LoudnessMode::Album] {
            assert_eq!(LoudnessMode::from_name(mode.as_str()), Some(mode));
        }
        assert_eq!(LoudnessMode::from_name("loud"), None);
        assert_eq!(LoudnessMode::default(), LoudnessMode::Track);
    }

    #[test]
    fn a_file_is_known_by_its_size_and_change_time() {
        let path = crate::test_files::temp_file("stamp.bin", b"1234");
        let stamp = FileStamp::of(&path).unwrap();
        assert_eq!(stamp.size, 4);
        assert_eq!(FileStamp::of(&path), Some(stamp));
        std::fs::write(&path, b"12345").unwrap();
        assert_ne!(FileStamp::of(&path), Some(stamp));
        assert_eq!(FileStamp::of(&path.with_extension("gone")), None);
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn tag_values_are_read_with_or_without_their_unit() {
        assert_eq!(parse_number("-6.52 dB"), Some(-6.52));
        assert_eq!(parse_number(" +1.20 dB "), Some(1.2));
        assert_eq!(parse_number("0.988525"), Some(0.988525));
        assert_eq!(parse_number("-3db"), Some(-3.0));
        assert_eq!(parse_number("loud"), None);
        assert_eq!(parse_number("NaN dB"), None);
        assert_eq!(parse_number(""), None);
    }

    #[test]
    fn the_gain_follows_the_mode_and_never_clips() {
        let db = |factor: f32| 20.0 * factor.log10();
        let tags = ReplayGainTags { track_gain: Some(-6.0), track_peak: Some(0.9), album_gain: Some(-4.0), album_peak: Some(0.95) };
        assert_eq!(gain_factor(LoudnessMode::Off, &tags, None), 1.0);
        assert!((db(gain_factor(LoudnessMode::Track, &tags, None)) - -6.0).abs() < 1e-3);
        assert!((db(gain_factor(LoudnessMode::Album, &tags, None)) - -4.0).abs() < 1e-3);
        // No album gain: by the song.
        let track_only = ReplayGainTags { album_gain: None, album_peak: None, ..tags };
        assert!((db(gain_factor(LoudnessMode::Album, &track_only, None)) - -6.0).abs() < 1e-3);

        // Untagged: from the measurement, to -18 LUFS.
        let quiet = MeasuredLoudness { lufs: -24.0, peak: 0.2 };
        assert!((db(gain_factor(LoudnessMode::Track, &ReplayGainTags::default(), Some(&quiet))) - 6.0).abs() < 1e-3);
        // Tags win over a measurement.
        assert!((db(gain_factor(LoudnessMode::Track, &tags, Some(&quiet))) - -6.0).abs() < 1e-3);
        // Nothing known: as it is.
        assert_eq!(gain_factor(LoudnessMode::Track, &ReplayGainTags::default(), None), 1.0);

        // Up 6 dB would take a 0.8 peak past full scale: only as far as 1.0.
        let loud_peak = MeasuredLoudness { lufs: -24.0, peak: 0.8 };
        let factor = gain_factor(LoudnessMode::Track, &ReplayGainTags::default(), Some(&loud_peak));
        assert!((factor * 0.8 - 1.0).abs() < 1e-4, "{factor}");
        // Already over full scale (a peak of 1.2): not turned up at all,
        // but not down for it either.
        let over = MeasuredLoudness { lufs: -24.0, peak: 1.2 };
        assert_eq!(gain_factor(LoudnessMode::Track, &ReplayGainTags::default(), Some(&over)), 1.0);
        // Turning down is never held back by the peak.
        let loud = MeasuredLoudness { lufs: -8.0, peak: 1.0 };
        assert!((db(gain_factor(LoudnessMode::Track, &ReplayGainTags::default(), Some(&loud))) - -10.0).abs() < 1e-3);

        // Far off measurements are followed only so far.
        let near_silent = MeasuredLoudness { lufs: -60.0, peak: 0.001 };
        assert!((db(gain_factor(LoudnessMode::Track, &ReplayGainTags::default(), Some(&near_silent))) - MAX_GAIN_DB).abs() < 1e-3);
        // Nonsense in the tags: as it is.
        let bad = ReplayGainTags { track_gain: Some(f32::INFINITY), ..Default::default() };
        assert_eq!(gain_factor(LoudnessMode::Track, &bad, None), 1.0);
    }

    /// A song file, tagged and untagged: its tags read back, and measured
    /// from the file itself.
    #[test]
    fn a_files_tags_are_read_and_its_loudness_measured() {
        let rate = 44_100;
        let bytes = crate::test_files::wav(rate, 2, rate * 4, |i, _| {
            0.25 * (2.0 * std::f32::consts::PI * 997.0 * i as f32 / rate as f32).sin()
        });
        let path = crate::test_files::temp_file("loudness.wav", &bytes);
        assert_eq!(read_replaygain(&path), ReplayGainTags::default());
        let measured = measure(&path, &AtomicBool::new(false)).unwrap();
        // Both channels at a quarter of full scale: 0 - 12.04 dB.
        assert!((measured.lufs - -12.04).abs() < 0.1, "{}", measured.lufs);
        assert!(measure(&path, &AtomicBool::new(true)).is_none(), "cancelled");

        {
            // Tagged as foobar2000 and the like write it: ID3v2 TXXX frames.
            use lofty::config::WriteOptions;
            use lofty::file::TaggedFileExt;
            use lofty::tag::{ItemKey, Tag, TagExt, TagType};
            let mut tag = Tag::new(TagType::Id3v2);
            tag.insert_text(ItemKey::ReplayGainTrackGain, "-5.50 dB".into());
            tag.insert_text(ItemKey::ReplayGainTrackPeak, "0.250000".into());
            tag.save_to_path(&path, WriteOptions::default()).unwrap();
            let file = lofty::read_from_path(&path).unwrap();
            assert!(file.tag(TagType::Id3v2).is_some());
        }
        let tags = read_replaygain(&path);
        assert_eq!(tags.track_gain, Some(-5.5));
        assert_eq!(tags.track_peak, Some(0.25));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
