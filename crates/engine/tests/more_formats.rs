//! The formats beyond the common ones: Opus (Ogg and WebM), Matroska audio,
//! MPEG layer II, AIFF and CAF. Each decodes to its full length -- an
//! encoder's start-up and padding left out where the file says how much --
//! with the sound in it, and shows its length and format in the playlist.

use engine::decoders::SymphoniaDecoder;
use engine::Decoder;
use std::path::{Path, PathBuf};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(name)
}

/// Every sample of `path`, interleaved, and its rate and channels.
fn decode(path: &Path) -> (Vec<f32>, u32, usize) {
    let mut decoder = SymphoniaDecoder::new();
    let info = decoder.open(path).unwrap_or_else(|e| panic!("{path:?}: {e}"));
    let mut buf = vec![0f32; 8192];
    let mut all = Vec::new();
    loop {
        match decoder.next_frame(&mut buf).unwrap() {
            0 => break,
            n => all.extend_from_slice(&buf[..n]),
        }
    }
    (all, info.sample_rate, usize::from(info.channels))
}

/// How much of the left channel's middle is a 440 Hz tone (1.0: all).
fn tone_in(samples: &[f32], rate: u32, channels: usize) -> f32 {
    let left: Vec<f32> = samples.chunks(channels).map(|f| f[0]).collect();
    let middle = &left[left.len() / 4..left.len() * 3 / 4];
    let w = 2.0 * std::f32::consts::PI * 440.0 / rate as f32;
    let (mut sin, mut cos, mut energy) = (0f32, 0f32, 0f32);
    for (i, x) in middle.iter().enumerate() {
        sin += x * (w * i as f32).sin();
        cos += x * (w * i as f32).cos();
        energy += x * x;
    }
    2.0 * (sin * sin + cos * cos) / (middle.len() as f32 * energy.max(1e-12))
}

/// A 1 s stereo 48 kHz PCM CAF of the tone (Core Audio Format, as macOS
/// apps save), written here: there's no encoder to make one with.
fn caf(dir: &Path) -> PathBuf {
    let rate = 48_000u32;
    let mut data = Vec::new();
    for i in 0..rate {
        let s = (8000.0 * (2.0 * std::f32::consts::PI * 440.0 * i as f32 / rate as f32).sin()) as i16;
        data.extend_from_slice(&s.to_be_bytes());
        data.extend_from_slice(&s.to_be_bytes());
    }
    let mut desc = f64::from(rate).to_be_bytes().to_vec();
    desc.extend_from_slice(b"lpcm");
    for field in [0u32, 4, 1, 2, 16] {
        desc.extend_from_slice(&field.to_be_bytes());
    }
    let mut bytes = b"caff".to_vec();
    bytes.extend_from_slice(&[0, 1, 0, 0]);
    bytes.extend_from_slice(b"desc");
    bytes.extend_from_slice(&(desc.len() as u64).to_be_bytes());
    bytes.extend_from_slice(&desc);
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(data.len() as u64 + 4).to_be_bytes());
    bytes.extend_from_slice(&0u32.to_be_bytes());
    bytes.extend_from_slice(&data);
    let path = dir.join("tone.caf");
    std::fs::write(&path, bytes).unwrap();
    path
}

#[test]
fn each_format_decodes_whole_and_shows_its_length() {
    let dir = std::env::temp_dir().join(format!("openbar5000-more-formats-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // (file, its frames: what was encoded, and what the file can't say to
    // leave out -- WebM keeps an Opus stream's end padding, MP2 rounds up
    // to whole frames of 1152; the length shown, and the format.)
    let cases = [
        (fixture("tone.opus"), 48_000, 0, 1.0, "Opus"),
        (fixture("tone.webm"), 48_000, 960, 1.0, "Opus"),
        (fixture("tone.mka"), 48_000, 0, 1.0, "FLAC"),
        (fixture("tone.mp2"), 48_000, 384, 1.008, "MP2"),
        (caf(&dir), 48_000, 0, 1.0, "CAF"),
    ];
    for (path, frames, extra, seconds, label) in cases {
        let (samples, rate, channels) = decode(&path);
        assert_eq!(rate, 48_000, "{path:?}");
        let got = samples.len() / channels;
        assert!(got >= frames && got <= frames + extra, "{path:?}: {got} frames");
        let tone = tone_in(&samples, rate, channels);
        assert!(tone > 0.99, "{path:?}: the tone is {tone}");
        let metadata = engine::load_metadata(&path);
        assert!((metadata.duration.as_secs_f64() - seconds).abs() < 0.01, "{path:?}: {:?}", metadata.duration);
        assert_eq!(metadata.format_label, label, "{path:?}");
        // The library's length too, where lofty reads no tags (CAF, Matroska).
        let library = engine::read_library_tags(&path).duration;
        assert!((library.as_secs_f64() - seconds).abs() < 0.01, "{path:?}: the library's length is {library:?}");
        assert!(engine::scan_audio_files(path.parent().unwrap()).contains(&path), "{path:?} not found by the scan");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Opus starts with the encoder's pre-skip left out, so seeking lands
/// where asked: the samples from 0.5 s on are those played straight through.
#[test]
fn opus_seeks_land_where_asked() {
    let path = fixture("tone.opus");
    let (all, rate, channels) = decode(&path);
    let mut decoder = SymphoniaDecoder::new();
    decoder.open(&path).unwrap();
    decoder.seek(std::time::Duration::from_millis(500)).unwrap();
    let mut buf = vec![0f32; 4800 * channels];
    let mut got = Vec::new();
    while got.len() < buf.len() {
        let n = decoder.next_frame(&mut buf[..]).unwrap();
        assert!(n > 0);
        got.extend_from_slice(&buf[..n]);
    }
    // How far `got` is from what plays `lag` frames after 0.5 s (a lossy
    // codec's state after a seek isn't quite the same: close, not equal).
    let off_by = |lag: usize| {
        let from = ((rate / 2) as usize + lag) * channels;
        let expected = &all[from..from + 4800 * channels];
        got[..expected.len()].iter().zip(expected).map(|(a, b)| (a - b).abs()).sum::<f32>() / expected.len() as f32
    };
    let here = off_by(0);
    assert!(here < 0.01, "off by {here} on average");
    // Landing the pre-skip (312 frames) late would be far off.
    assert!(off_by(312) > 10.0 * here, "{} vs {here}", off_by(312));
}
