//! The converter: a song decoded and written anew as a FLAC or WAV file,
//! its tags and front cover with it -- a CUE album's songs as files of
//! their own, a WAV rip made FLAC. Lossless: what a lossless song holds
//! comes out the same, sample for sample, at its own bit depth.
//!
//! Written as it's decoded (a whole CUE album doesn't fit in memory well),
//! into a hidden file put in place once it's whole.

use std::fs::File;
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::cue::TrackDecoder;
use crate::tag_editor::{PictureKind, TagEdit, TagField};
use crate::Decoder;

/// What songs are converted to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputFormat {
    /// FLAC: lossless and about half the size of WAV.
    Flac,
    /// WAV: plain PCM, for anything that reads audio.
    Wav,
}

impl OutputFormat {
    /// Its files' extension.
    pub fn extension(self) -> &'static str {
        match self {
            Self::Flac => "flac",
            Self::Wav => "wav",
        }
    }

    /// Its name, as shown.
    pub fn label(self) -> &'static str {
        match self {
            Self::Flac => "FLAC",
            Self::Wav => "WAV",
        }
    }

    /// The format named `name` ("flac", "wav").
    pub fn from_name(name: &str) -> Option<Self> {
        [Self::Flac, Self::Wav].into_iter().find(|f| f.extension() == name)
    }
}

/// Frames in a FLAC block: libFLAC's usual.
const FLAC_BLOCK: usize = 4096;

/// Converts the song at `path` (a CUE song too) to `format`, into a new
/// file in `dir` -- never over one that's there: "Song (2).flac" then.
/// Returns the new file's path. `cancel` stops it, leaving nothing behind.
pub fn convert(path: &Path, dir: &Path, format: OutputFormat, cancel: &AtomicBool) -> Result<PathBuf, String> {
    let mut decoder = TrackDecoder::new();
    let info = decoder.open(path).map_err(|e| format!("couldn't be read: {e}"))?;
    let channels = usize::from(info.channels.max(1));
    if channels > 8 {
        return Err(format!("has {channels} channels, and 8 is the most here"));
    }
    let bits = output_bits(path, info.bits_per_sample);
    std::fs::create_dir_all(dir).map_err(|e| format!("couldn't be written to {}: {e}", dir.display()))?;
    let target = free_name(dir, &file_name(path), format.extension());
    let partial = dir.join(format!(
        ".{}.partial",
        target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
    ));
    let written = (|| {
        let file = File::create(&partial).map_err(|e| format!("couldn't be written to {}: {e}", dir.display()))?;
        let mut samples = PcmReader { decoder: &mut decoder, buffer: vec![0.0; FLAC_BLOCK * channels], bits, cancel };
        match format {
            OutputFormat::Flac => write_flac(file, &mut samples, info.sample_rate, channels, bits)?,
            OutputFormat::Wav => write_wav(file, &mut samples, info.sample_rate, channels, bits)?,
        }
        copy_tags(path, &partial)?;
        std::fs::rename(&partial, &target).map_err(|e| format!("couldn't be put in place as {}: {e}", target.display()))
    })();
    match written {
        Ok(()) => Ok(target),
        Err(e) => {
            let _ = std::fs::remove_file(&partial);
            Err(e)
        }
    }
}

/// The bit depth a song is written at: its own when it's lossless (16 or
/// 24; 32-bit float made 24), else 16 -- a lossy song's decoded samples
/// have no depth of their own, and 16 bits hold what it has.
fn output_bits(path: &Path, decoded_bits: u16) -> u32 {
    let lossless = crate::read_details(&crate::track_file(path)).lossless;
    match (lossless, decoded_bits) {
        (true, 17..) => 24,
        _ => 16,
    }
}

/// The new file's name, before its extension: a CUE song's number and
/// title ("03 Song"), else the file's own name.
fn file_name(path: &Path) -> String {
    let name = if let Some((_, track)) = crate::cue::find_cue_track(path) {
        if track.title.trim().is_empty() {
            format!("{:02}", track.number)
        } else {
            format!("{:02} {}", track.number, track.title.trim())
        }
    } else {
        path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    };
    let clean = safe_file_name(&name);
    if clean.is_empty() { "Song".to_string() } else { clean }
}

/// `name` made a file name every system takes: no separators or other
/// characters they refuse, no leading dot (a hidden file), no dot or space
/// at the end, not a Windows device name ("CON", "COM1"...). Empty if
/// nothing of it is left.
pub fn safe_file_name(name: &str) -> String {
    let name: String = name
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '_' } else { c })
        .collect();
    let name = name.trim().trim_start_matches(['.', ' ']).trim_end_matches(['.', ' ']);
    let upper = name.to_ascii_uppercase();
    let device = matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (upper.len() == 4
            && (upper.starts_with("COM") || upper.starts_with("LPT"))
            && upper.as_bytes()[3].is_ascii_digit());
    if device { format!("{name}_") } else { name.to_string() }
}

/// `dir/name.extension`, or `name (2)`, `name (3)`... if that's taken.
fn free_name(dir: &Path, name: &str, extension: &str) -> PathBuf {
    (1..)
        .map(|n| if n == 1 { dir.join(format!("{name}.{extension}")) } else { dir.join(format!("{name} ({n}).{extension}")) })
        .find(|path| !path.exists())
        .expect("some number is free")
}

/// Decoded samples as integers of the output's depth.
struct PcmReader<'a> {
    decoder: &'a mut TrackDecoder,
    buffer: Vec<f32>,
    bits: u32,
    cancel: &'a AtomicBool,
}

impl PcmReader<'_> {
    /// The next samples (interleaved, whole frames); empty at the end.
    fn next(&mut self, out: &mut Vec<i32>) -> Result<(), String> {
        out.clear();
        if self.cancel.load(Ordering::Relaxed) {
            return Err("was stopped".into());
        }
        let read = self.decoder.next_frame(&mut self.buffer).map_err(|e| format!("couldn't be decoded: {e}"))?;
        let scale = (1u32 << (self.bits - 1)) as f32;
        let (low, high) = (-(scale as i32), scale as i32 - 1);
        // Exact for samples that came from integers of this depth.
        out.extend(self.buffer[..read].iter().map(|&s| ((s * scale).round() as i32).clamp(low, high)));
        Ok(())
    }
}

fn write_error(e: impl std::fmt::Display) -> String {
    format!("couldn't be written: {e}")
}

/// A FLAC stream: a STREAMINFO header, the frames as they're encoded, then
/// the header again with what's known only at the end (length, MD5).
fn write_flac(file: File, samples: &mut PcmReader, rate: u32, channels: usize, bits: u32) -> Result<(), String> {
    use flacenc::component::BitRepr;
    use flacenc::error::Verify;
    use flacenc::source::{Context, Fill, FrameBuf};

    let config = flacenc::config::Encoder::default().into_verified().map_err(|(_, e)| write_error(format!("{e:?}")))?;
    // flacenc's Rice codes go up to parameter 14 only: for a block of
    // near-full-scale noise at 24 bits that comes out far bigger than the
    // samples themselves. Such a block is written as they are instead.
    let verbatim = {
        let mut config = flacenc::config::Encoder::default();
        config.subframe_coding.use_lpc = false;
        config.subframe_coding.use_fixed = false;
        config.into_verified().map_err(|(_, e)| write_error(format!("{e:?}")))?
    };
    let mut header = flacenc::component::Stream::new(rate as usize, channels, bits as usize).map_err(|e| write_error(format!("{e:?}")))?;
    let header_bytes = |header: &flacenc::component::Stream| -> Result<Vec<u8>, String> {
        let mut sink = flacenc::bitsink::ByteSink::new();
        header.write(&mut sink).map_err(|e| write_error(format!("{e:?}")))?;
        Ok(sink.into_inner())
    };
    let mut out = BufWriter::new(file);
    out.write_all(&header_bytes(&header)?).map_err(write_error)?;

    let mut buffer = FrameBuf::with_size(channels, FLAC_BLOCK).map_err(|e| write_error(format!("{e:?}")))?;
    let mut context = Context::new(bits as usize, channels);
    let (mut block, mut decoded) = (Vec::with_capacity(FLAC_BLOCK * channels), Vec::new());
    let mut sink = flacenc::bitsink::ByteSink::new();
    let mut encode = |block: &[i32], header: &mut flacenc::component::Stream, out: &mut BufWriter<File>| -> Result<(), String> {
        (&mut buffer, &mut context).fill_interleaved(block).map_err(|e| write_error(format!("{e:?}")))?;
        let number = context.current_frame_number().unwrap_or(0);
        let mut frame = flacenc::encode_fixed_size_frame(&config, &buffer, number, header.stream_info())
            .map_err(|e| write_error(format!("{e:?}")))?;
        // The samples as they are, plus room for the frame's own headers.
        let plain_bits = block.len() * bits as usize + 64 * (channels + 2);
        if frame.count_bits() > plain_bits {
            frame = flacenc::encode_fixed_size_frame(&verbatim, &buffer, number, header.stream_info())
                .map_err(|e| write_error(format!("{e:?}")))?;
        }
        header.stream_info_mut().update_frame_info(&frame);
        sink.clear();
        frame.write(&mut sink).map_err(|e| write_error(format!("{e:?}")))?;
        out.write_all(sink.as_slice()).map_err(write_error)
    };
    loop {
        samples.next(&mut decoded)?;
        if decoded.is_empty() {
            break;
        }
        for &sample in &decoded {
            block.push(sample);
            if block.len() == FLAC_BLOCK * channels {
                encode(&block, &mut header, &mut out)?;
                block.clear();
            }
        }
    }
    if !block.is_empty() {
        encode(&block, &mut header, &mut out)?;
    }
    let info = header.stream_info_mut();
    info.set_md5_digest(&context.md5_digest());
    info.set_total_samples(context.total_samples());
    info.set_block_sizes(FLAC_BLOCK, FLAC_BLOCK).map_err(|e| write_error(format!("{e:?}")))?;
    let mut file = out.into_inner().map_err(|e| write_error(e.error()))?;
    file.seek(SeekFrom::Start(0)).map_err(write_error)?;
    file.write_all(&header_bytes(&header)?).map_err(write_error)?;
    file.sync_all().map_err(write_error)
}

/// A PCM WAV file, its sizes filled in at the end.
fn write_wav(file: File, samples: &mut PcmReader, rate: u32, channels: usize, bits: u32) -> Result<(), String> {
    let bytes_per_sample = (bits / 8) as usize;
    let header = |data: u64| -> Vec<u8> {
        let data = u32::try_from(data).unwrap_or(u32::MAX);
        let block = (channels * bytes_per_sample) as u16;
        let mut h = b"RIFF".to_vec();
        h.extend_from_slice(&data.saturating_add(36).to_le_bytes());
        h.extend_from_slice(b"WAVEfmt ");
        h.extend_from_slice(&16u32.to_le_bytes());
        h.extend_from_slice(&1u16.to_le_bytes());
        h.extend_from_slice(&(channels as u16).to_le_bytes());
        h.extend_from_slice(&rate.to_le_bytes());
        h.extend_from_slice(&(rate * u32::from(block)).to_le_bytes());
        h.extend_from_slice(&block.to_le_bytes());
        h.extend_from_slice(&(bits as u16).to_le_bytes());
        h.extend_from_slice(b"data");
        h.extend_from_slice(&data.to_le_bytes());
        h
    };
    let mut out = BufWriter::new(file);
    out.write_all(&header(0)).map_err(write_error)?;
    let (mut decoded, mut bytes, mut data) = (Vec::new(), Vec::new(), 0u64);
    loop {
        samples.next(&mut decoded)?;
        if decoded.is_empty() {
            break;
        }
        bytes.clear();
        for &sample in &decoded {
            bytes.extend_from_slice(&sample.to_le_bytes()[..bytes_per_sample]);
        }
        data += bytes.len() as u64;
        // Said as soon as it's known, not after writing 4 GB.
        if data > u64::from(u32::MAX - 36) {
            return Err("is too long for a WAV file (4 GB at most)".into());
        }
        out.write_all(&bytes).map_err(write_error)?;
    }
    let mut file = out.into_inner().map_err(|e| write_error(e.error()))?;
    file.seek(SeekFrom::Start(0)).map_err(write_error)?;
    file.write_all(&header(data)).map_err(write_error)?;
    file.sync_all().map_err(write_error)
}

/// The song's tags and front cover, written into the new file. A CUE
/// song's come from its sheet; its cover is the folder's, if any.
fn copy_tags(source: &Path, target: &Path) -> Result<(), String> {
    let metadata = crate::load_metadata(source);
    let fields: Vec<(TagField, String)> = match crate::read_tag_fields(source) {
        Ok(fields) if crate::cue::cue_track(source).is_none() => fields,
        // A CUE song's, or a file whose tags don't read: as loaded.
        _ => [
            (TagField::Title, metadata.title.clone()),
            (TagField::Artist, metadata.artist.clone()),
            (TagField::AlbumArtist, metadata.album_artist.clone()),
            (TagField::Album, metadata.album.clone()),
            (TagField::Date, metadata.date.clone()),
            (TagField::Genre, metadata.genre.clone()),
            (TagField::Composer, metadata.composer.clone()),
            (TagField::TrackNumber, metadata.track_number.map(|n| n.to_string()).unwrap_or_default()),
            (TagField::DiscNumber, metadata.disc_number.map(|n| n.to_string()).unwrap_or_default()),
        ]
        .into_iter()
        .collect(),
    };
    let fields: Vec<_> = fields.into_iter().filter(|(_, value)| !value.trim().is_empty()).collect();
    let cover = crate::tag_editor::front_cover_bytes(source).or_else(|| crate::folder_art::folder_cover(source).and_then(|cover| std::fs::read(cover).ok()));
    let edit = TagEdit { fields, pictures: cover.map(|bytes| vec![(PictureKind::Front, Some(bytes))]).unwrap_or_default() };
    // Lyrics and ReplayGain: theirs too.
    crate::tag_editor::edit_tags(target, &edit).map_err(|e| format!("lost its tags ({e})"))?;
    let tags = crate::read_replaygain(source);
    if tags != crate::ReplayGainTags::default() {
        crate::write_replaygain(target, &tags).map_err(|e| format!("lost its ReplayGain tags ({e})"))?;
    }
    if let Some(lyrics) = crate::read_lyrics(source).filter(|l| !l.trim().is_empty()) {
        crate::write_lyrics(target, &lyrics).map_err(|e| format!("lost its lyrics ({e})"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_kept_clean_and_free() {
        let dir = std::env::temp_dir().join(format!("openbar5000-convert-names-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(file_name(Path::new("/m/Song.mp3")), "Song");
        assert_eq!(free_name(&dir, "Song", "flac"), dir.join("Song.flac"));
        std::fs::write(dir.join("Song.flac"), b"").unwrap();
        std::fs::write(dir.join("Song (2).flac"), b"").unwrap();
        assert_eq!(free_name(&dir, "Song", "flac"), dir.join("Song (3).flac"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
