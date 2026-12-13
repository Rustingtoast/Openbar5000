//! The converter: songs written anew as FLAC or WAV come out the same,
//! sample for sample, with their tags; a CUE album's songs as files of
//! their own.

use engine::decoders::SymphoniaDecoder;
use engine::{OutputFormat, TagField};
use plugin_api::Decoder;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

fn scratch(test: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("openbar5000-convert-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A PCM WAV of `frames` frames at `bits` (16 or 24): a tone with some
/// noise, different in each channel, so nothing compresses away to
/// nothing.
fn wav(path: &Path, rate: u32, channels: u16, bits: u16, frames: u32) {
    let bytes_per_sample = usize::from(bits / 8);
    let full = (1i64 << (bits - 1)) - 1;
    let mut seed = 0x2545_f491u32;
    let mut data = Vec::new();
    for i in 0..frames {
        for c in 0..channels {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let noise = (seed % 2001) as f64 / 1000.0 - 1.0;
            let tone = (2.0 * std::f64::consts::PI * (440.0 + 110.0 * f64::from(c)) * f64::from(i) / f64::from(rate)).sin();
            let value = ((0.6 * tone + 0.05 * noise) * full as f64) as i32;
            data.extend_from_slice(&value.to_le_bytes()[..bytes_per_sample]);
        }
    }
    let block = channels * (bits / 8);
    let mut bytes = b"RIFF".to_vec();
    bytes.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&channels.to_le_bytes());
    bytes.extend_from_slice(&rate.to_le_bytes());
    bytes.extend_from_slice(&(rate * u32::from(block)).to_le_bytes());
    bytes.extend_from_slice(&block.to_le_bytes());
    bytes.extend_from_slice(&bits.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&data);
    std::fs::write(path, bytes).unwrap();
}

/// Every sample of `path`, and its rate and channels.
fn decoded(path: &Path) -> (Vec<f32>, u32, u16) {
    let mut decoder = SymphoniaDecoder::new();
    let info = decoder.open(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut samples = Vec::new();
    let mut buffer = [0.0f32; 4096];
    loop {
        let read = decoder.next_frame(&mut buffer).unwrap();
        if read == 0 {
            break;
        }
        samples.extend_from_slice(&buffer[..read]);
    }
    (samples, info.sample_rate, info.channels)
}

fn not_stopped() -> AtomicBool {
    AtomicBool::new(false)
}

/// WAV to FLAC and back to WAV: the same samples, at 16 and at 24 bits
/// (loud noise in these, the worst case for its size),
/// mono to 6 channels, a length that isn't a whole number of FLAC blocks;
/// the FLAC smaller, its length and MD5 right (a stream's header is
/// written last).
#[test]
fn a_lossless_song_converts_sample_for_sample() {
    let dir = scratch("lossless");
    for (rate, channels, bits) in [(44_100, 2, 16), (96_000, 2, 24), (48_000, 1, 16), (48_000, 6, 24)] {
        let source = dir.join(format!("song-{rate}-{channels}-{bits}.wav"));
        wav(&source, rate, channels, bits, 10_007);
        let flac = engine::convert(&source, &dir.join("flac"), OutputFormat::Flac, &not_stopped()).unwrap();
        assert_eq!(flac.extension().unwrap(), "flac");
        // Smaller -- and never much bigger, even for the noisiest 24 bits
        // (written as they are, see `write_flac`); 2 KiB: tags and padding.
        let (wav_size, flac_size) = (std::fs::metadata(&source).unwrap().len(), std::fs::metadata(&flac).unwrap().len());
        assert!(flac_size < wav_size + 2048, "{}: {wav_size} -> {flac_size}", flac.display());
        let (original, ..) = decoded(&source);
        let (converted, flac_rate, flac_channels) = decoded(&flac);
        assert_eq!((flac_rate, flac_channels), (rate, channels));
        assert_eq!(converted.len(), original.len(), "{rate}/{channels}/{bits}: every sample");
        assert!(converted == original, "{rate}/{channels}/{bits}: the same samples");
        let details = engine::read_details(&flac);
        assert_eq!(details.bits_per_sample, Some(bits as u8), "{rate}/{channels}/{bits}");
        // STREAMINFO, after "fLaC" and its block header: 36 bits of
        // length after rate, channels and depth, then the MD5.
        let bytes = std::fs::read(&flac).unwrap();
        let info = &bytes[8..42];
        let length = (u64::from(info[13] & 0x0f) << 32) | u64::from(u32::from_be_bytes(info[14..18].try_into().unwrap()));
        assert_eq!(length, 10_007, "the header's length");
        assert!(info[18..34].iter().any(|&b| b != 0), "its MD5");

        let back = engine::convert(&flac, &dir.join("wav"), OutputFormat::Wav, &not_stopped()).unwrap();
        assert!(decoded(&back).0 == original, "{rate}/{channels}/{bits}: back to WAV");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A song's tags and front cover go with it; a name that's taken isn't
/// written over; a conversion stopped leaves nothing.
#[test]
fn tags_go_along_and_nothing_is_overwritten() {
    let dir = scratch("tags");
    let source = dir.join("song.wav");
    wav(&source, 44_100, 2, 16, 44_100);
    let png = {
        let mut bytes = Vec::new();
        image::DynamicImage::new_rgb8(30, 30).write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png).unwrap();
        bytes
    };
    let edit = engine::TagEdit {
        fields: vec![
            (TagField::Title, "A Song".into()),
            (TagField::Artist, "Someone".into()),
            (TagField::Album, "An Album".into()),
            (TagField::TrackNumber, "4".into()),
        ],
        pictures: vec![(engine::PictureKind::Front, Some(png))],
    };
    engine::edit_tags(&source, &edit).unwrap();
    let out = dir.join("out");
    let first = engine::convert(&source, &out, OutputFormat::Flac, &not_stopped()).unwrap();
    let second = engine::convert(&source, &out, OutputFormat::Flac, &not_stopped()).unwrap();
    assert_eq!((first.file_name().unwrap(), second.file_name().unwrap()), ("song.flac".as_ref(), "song (2).flac".as_ref()));
    let metadata = engine::load_metadata(&first);
    assert_eq!((metadata.title.as_str(), metadata.artist.as_str(), metadata.album.as_str()), ("A Song", "Someone", "An Album"));
    assert_eq!(metadata.track_number, Some(4));
    assert_eq!(engine::read_pictures(&first).len(), 1, "the cover");

    let stopped = AtomicBool::new(true);
    assert!(engine::convert(&source, &out, OutputFormat::Flac, &stopped).is_err());
    let left: Vec<_> = std::fs::read_dir(&out).unwrap().map(|e| e.unwrap().file_name()).collect();
    assert_eq!(left.len(), 2, "nothing more: {left:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A CUE album's songs come out as files of their own, named by number and
/// title, each with its own samples and its tags from the sheet.
#[test]
fn a_cue_albums_songs_become_files() {
    let dir = scratch("cue");
    let audio = dir.join("album.wav");
    // 3 s: the second song starts at 1 s 30/75.
    wav(&audio, 44_100, 2, 16, 3 * 44_100);
    let sheet = dir.join("album.cue");
    std::fs::write(
        &sheet,
        "PERFORMER \"Band\"\nTITLE \"Album\"\nREM DATE 1999\nFILE \"album.wav\" WAVE\n  TRACK 01 AUDIO\n    TITLE \"First: Part\"\n    INDEX 01 00:00:00\n  TRACK 02 AUDIO\n    TITLE \"Second\"\n    INDEX 01 00:01:30\n",
    )
    .unwrap();
    let out = dir.join("split");
    let one = engine::convert(&engine::cue_track_path(&sheet, 1), &out, OutputFormat::Flac, &not_stopped()).unwrap();
    let two = engine::convert(&engine::cue_track_path(&sheet, 2), &out, OutputFormat::Flac, &not_stopped()).unwrap();
    assert_eq!(one.file_name().unwrap(), "01 First_ Part.flac", "no colon in a name");
    assert_eq!(two.file_name().unwrap(), "02 Second.flac");
    let (whole, ..) = decoded(&audio);
    let (a, b) = (decoded(&one).0, decoded(&two).0);
    // 1 s 30/75 = 1.4 s.
    assert_eq!(a.len(), 2 * 61_740);
    assert!(a[..] == whole[..a.len()] && b[..] == whole[a.len()..], "the album's samples, split");
    let tags = engine::load_metadata(&two);
    assert_eq!((tags.title.as_str(), tags.artist.as_str(), tags.album.as_str(), tags.date.as_str()), ("Second", "Band", "Album", "1999"));
    assert_eq!(tags.track_number, Some(2));
    std::fs::remove_dir_all(&dir).unwrap();
}
