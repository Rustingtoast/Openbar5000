//! Example Openbar5000 format plugin: plays `.tone` files.
//!
//! A `.tone` file is text: a frequency in Hz and a length in seconds, such
//! as `440 2`. It plays as a quiet sine at that frequency, mono, 8 kHz.
//! Small on purpose: it shows everything a plugin adding a file type needs
//! -- the decoder's vtable (open, decode, seek, its format) and the
//! manifest's `create_decoder` -- with `formats = ["tone"]` in its
//! `plugin.toml` telling the player which files are its own.

use plugin_api::abi::{AbiHeader, AbiStatus, DecoderVtable, PluginManifest, ServiceHandle, ABI_VERSION};
use plugin_api::AudioInfo;
use std::ffi::c_void;

/// Frames a second.
const RATE: u32 = 8_000;
/// How loud the tone is (of full scale): quiet, it's an example.
const LEVEL: f32 = 0.2;
/// The longest a tone may be, so a typo can't ask for days of audio.
const MAX_SECONDS: f64 = 3600.0;

/// One open `.tone` file.
#[derive(Default)]
struct Tone {
    frequency: f64,
    /// Its length, in frames.
    frames: u64,
    /// The next frame to decode.
    at: u64,
}

impl Tone {
    fn info(&self) -> AudioInfo {
        AudioInfo { sample_rate: RATE, channels: 1, bits_per_sample: 16, duration_ms: self.frames * 1000 / u64::from(RATE) }
    }
}

/// "440 2": the frequency (above 0, below half the rate) and the seconds.
fn parse(text: &str) -> Option<(f64, f64)> {
    let mut words = text.split_whitespace().map(str::parse::<f64>);
    let (Some(Ok(frequency)), Some(Ok(seconds)), None) = (words.next(), words.next(), words.next()) else {
        return None;
    };
    let fine = frequency > 0.0 && frequency < f64::from(RATE) / 2.0 && seconds > 0.0 && seconds <= MAX_SECONDS;
    fine.then_some((frequency, seconds))
}

unsafe extern "C" fn open(instance: *mut c_void, path_utf8: *const u8, path_len: usize, out_info: *mut AudioInfo) -> AbiStatus {
    let tone = &mut *(instance as *mut Tone);
    let path = String::from_utf8_lossy(std::slice::from_raw_parts(path_utf8, path_len)).into_owned();
    let Ok(text) = std::fs::read_to_string(&path) else {
        return AbiStatus::IoError;
    };
    let Some((frequency, seconds)) = parse(&text) else {
        return AbiStatus::UnsupportedFormat;
    };
    *tone = Tone { frequency, frames: (seconds * f64::from(RATE)).round() as u64, at: 0 };
    *out_info = tone.info();
    AbiStatus::Ok
}

unsafe extern "C" fn next_frame(instance: *mut c_void, out: *mut f32, capacity: usize, written: *mut usize) -> AbiStatus {
    let tone = &mut *(instance as *mut Tone);
    let left = tone.frames - tone.at;
    if left == 0 {
        *written = 0;
        return AbiStatus::EndOfStream;
    }
    let n = (capacity as u64).min(left) as usize;
    let samples = std::slice::from_raw_parts_mut(out, n);
    for (i, sample) in samples.iter_mut().enumerate() {
        let t = (tone.at + i as u64) as f64 / f64::from(RATE);
        *sample = LEVEL * (std::f64::consts::TAU * tone.frequency * t).sin() as f32;
    }
    tone.at += n as u64;
    *written = n;
    AbiStatus::Ok
}

unsafe extern "C" fn seek(instance: *mut c_void, pos_ms: u64) -> AbiStatus {
    let tone = &mut *(instance as *mut Tone);
    tone.at = pos_ms.saturating_mul(u64::from(RATE)).checked_div(1000).unwrap_or(0).min(tone.frames);
    AbiStatus::Ok
}

unsafe extern "C" fn info(instance: *mut c_void, out_info: *mut AudioInfo) {
    *out_info = (*(instance as *const Tone)).info();
}

unsafe extern "C" fn destroy(instance: *mut c_void) {
    drop(Box::from_raw(instance as *mut Tone));
}

static DECODER_VTABLE: DecoderVtable = DecoderVtable {
    header: AbiHeader::new(std::mem::size_of::<DecoderVtable>()),
    open,
    next_frame,
    seek,
    info,
    destroy,
};

/// A new decoder: the player asks for one for each song it opens.
unsafe extern "C" fn create_decoder() -> ServiceHandle<DecoderVtable> {
    ServiceHandle { instance: Box::into_raw(Box::<Tone>::default()) as *mut c_void, vtable: &DECODER_VTABLE }
}

const PLUGIN_NAME: &[u8] = b"Tone Files";
const PLUGIN_VERSION: &[u8] = b"0.1.0";

static MANIFEST: PluginManifest = PluginManifest {
    header: AbiHeader::new(std::mem::size_of::<PluginManifest>()),
    name_utf8: PLUGIN_NAME.as_ptr(),
    name_len: PLUGIN_NAME.len(),
    version_utf8: PLUGIN_VERSION.as_ptr(),
    version_len: PLUGIN_VERSION.len(),
    min_host_abi: ABI_VERSION,
    max_host_abi: ABI_VERSION,
    create_decoder: Some(create_decoder),
    create_dsp: None,
    create_output: None,
};

/// The entry point the player calls first: this plugin's manifest, or
/// nothing for a player of another major ABI version.
#[no_mangle]
pub extern "C" fn openbar5000_plugin_entry(host_abi_version: u32) -> *const PluginManifest {
    if plugin_api::abi::abi_major(host_abi_version) != plugin_api::abi::abi_major(ABI_VERSION) {
        return std::ptr::null();
    }
    &MANIFEST
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tone_files_read_and_nonsense_does_not() {
        assert_eq!(parse("440 2"), Some((440.0, 2.0)));
        assert_eq!(parse(" 220.5\n0.5 "), Some((220.5, 0.5)));
        for bad in ["", "440", "440 2 3", "x 2", "0 2", "5000 2", "440 0", "440 99999", "440 NaN"] {
            assert_eq!(parse(bad), None, "{bad:?}");
        }
    }
}
