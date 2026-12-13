//! A plugin's services as the `plugin-api` traits: each call goes through
//! its vtable, and each status back into the trait's error.

use plugin_api::abi::{AbiStatus, DecoderVtable, DspVtable, OutputVtable, ServiceHandle};
use plugin_api::{AudioInfo, DecodeError, Decoder, Dsp, OutputError, OutputSink};
use std::sync::Arc;
use std::time::Duration;

/// The plugin library a proxy calls into, kept loaded for as long as the
/// proxy exists -- wherever it goes (the playback thread, for an effect).
/// After the handle in each proxy: a proxy's `Drop` (`destroy`) runs before
/// its fields drop, so the library is still there for it.
pub type SharedLibrary = Arc<libloading::Library>;

fn status_to_decode_error(status: AbiStatus) -> DecodeError {
    match status {
        AbiStatus::EndOfStream => DecodeError::EndOfStream,
        AbiStatus::IoError => DecodeError::IoError("plugin io error".into()),
        AbiStatus::CorruptStream => {
            DecodeError::CorruptStream("plugin reported corrupt stream".into())
        }
        AbiStatus::SeekUnsupported => DecodeError::SeekUnsupported,
        _ => DecodeError::UnsupportedFormat,
    }
}

fn status_to_output_error(status: AbiStatus) -> OutputError {
    match status {
        AbiStatus::DeviceUnavailable => {
            OutputError::DeviceUnavailable("plugin device unavailable".into())
        }
        AbiStatus::StreamError => OutputError::StreamError("plugin stream error".into()),
        _ => OutputError::UnsupportedConfig {
            sample_rate: 0,
            channels: 0,
        },
    }
}

/// Wraps a loaded plugin's [`DecoderVtable`] so engine code can use it as an
/// ordinary `Box<dyn Decoder>`, indistinguishable from a built-in decoder.
///
/// # Safety
/// The caller must guarantee `handle` came from a successfully negotiated
/// plugin entry call and that the owning `libloading::Library` outlives this
/// proxy (held by [`crate::LoadedPlugin`]).
pub struct DecoderProxy {
    handle: ServiceHandle<DecoderVtable>,
    _library: Option<SharedLibrary>,
}

impl DecoderProxy {
    /// # Safety
    /// See struct-level docs.
    pub unsafe fn new(handle: ServiceHandle<DecoderVtable>, library: Option<SharedLibrary>) -> Self {
        Self { handle, _library: library }
    }
}

impl Decoder for DecoderProxy {
    fn open(&mut self, path: &std::path::Path) -> Result<AudioInfo, DecodeError> {
        let path_str = path.to_string_lossy();
        let bytes = path_str.as_bytes();
        let mut info = AudioInfo {
            sample_rate: 0,
            channels: 0,
            bits_per_sample: 0,
            duration_ms: 0,
        };
        let vtable = unsafe { &*self.handle.vtable };
        let status =
            unsafe { (vtable.open)(self.handle.instance, bytes.as_ptr(), bytes.len(), &mut info) };
        match status {
            AbiStatus::Ok => Ok(info),
            other => Err(status_to_decode_error(other)),
        }
    }

    fn next_frame(&mut self, out: &mut [f32]) -> Result<usize, DecodeError> {
        let vtable = unsafe { &*self.handle.vtable };
        let mut written = 0usize;
        let status = unsafe {
            (vtable.next_frame)(
                self.handle.instance,
                out.as_mut_ptr(),
                out.len(),
                &mut written,
            )
        };
        match status {
            // Never more than there's room for, whatever the plugin says.
            AbiStatus::Ok => Ok(written.min(out.len())),
            AbiStatus::EndOfStream => Ok(0),
            other => Err(status_to_decode_error(other)),
        }
    }

    fn seek(&mut self, pos: Duration) -> Result<(), DecodeError> {
        let vtable = unsafe { &*self.handle.vtable };
        let status = unsafe { (vtable.seek)(self.handle.instance, pos.as_millis() as u64) };
        match status {
            AbiStatus::Ok => Ok(()),
            other => Err(status_to_decode_error(other)),
        }
    }

    fn info(&self) -> AudioInfo {
        let vtable = unsafe { &*self.handle.vtable };
        let mut info = AudioInfo {
            sample_rate: 0,
            channels: 0,
            bits_per_sample: 0,
            duration_ms: 0,
        };
        unsafe { (vtable.info)(self.handle.instance, &mut info) };
        info
    }
}

impl Drop for DecoderProxy {
    fn drop(&mut self) {
        let vtable = unsafe { &*self.handle.vtable };
        unsafe { (vtable.destroy)(self.handle.instance) };
    }
}

unsafe impl Send for DecoderProxy {}

/// Proxy for a loaded [`DspVtable`] service; see [`DecoderProxy`] for the
/// safety contract.
pub struct DspProxy {
    handle: ServiceHandle<DspVtable>,
    /// Asked for once, when made: `name` takes `&self`, which can't be
    /// written through.
    name: String,
    _library: Option<SharedLibrary>,
}

impl DspProxy {
    /// # Safety
    /// See [`DecoderProxy`].
    pub unsafe fn new(handle: ServiceHandle<DspVtable>, library: Option<SharedLibrary>) -> Self {
        let mut buf = [0u8; 64];
        let vtable = unsafe { &*handle.vtable };
        let len = unsafe { (vtable.name)(handle.instance, buf.as_mut_ptr(), buf.len()) };
        let name = String::from_utf8_lossy(&buf[..len.min(buf.len())]).into_owned();
        Self { handle, name, _library: library }
    }
}

impl Dsp for DspProxy {
    fn name(&self) -> &str {
        &self.name
    }

    fn process(&mut self, samples: &mut [f32], channels: u16) {
        let vtable = unsafe { &*self.handle.vtable };
        unsafe {
            (vtable.process)(
                self.handle.instance,
                samples.as_mut_ptr(),
                samples.len(),
                channels,
            )
        };
    }

    fn reset(&mut self) {
        let vtable = unsafe { &*self.handle.vtable };
        unsafe { (vtable.reset)(self.handle.instance) };
    }
}

impl Drop for DspProxy {
    fn drop(&mut self) {
        let vtable = unsafe { &*self.handle.vtable };
        unsafe { (vtable.destroy)(self.handle.instance) };
    }
}

unsafe impl Send for DspProxy {}

/// Proxy for a loaded [`OutputVtable`] service; see [`DecoderProxy`] for the
/// safety contract.
pub struct OutputProxy {
    handle: ServiceHandle<OutputVtable>,
    _library: Option<SharedLibrary>,
}

impl OutputProxy {
    /// # Safety
    /// See [`DecoderProxy`].
    pub unsafe fn new(handle: ServiceHandle<OutputVtable>, library: Option<SharedLibrary>) -> Self {
        Self { handle, _library: library }
    }
}

impl OutputSink for OutputProxy {
    fn configure(&mut self, sample_rate: u32, channels: u16) -> Result<(), OutputError> {
        let vtable = unsafe { &*self.handle.vtable };
        let status = unsafe { (vtable.configure)(self.handle.instance, sample_rate, channels) };
        match status {
            AbiStatus::Ok => Ok(()),
            other => Err(status_to_output_error(other)),
        }
    }

    fn write(&mut self, samples: &[f32]) -> Result<(), OutputError> {
        let vtable = unsafe { &*self.handle.vtable };
        let status =
            unsafe { (vtable.write)(self.handle.instance, samples.as_ptr(), samples.len()) };
        match status {
            AbiStatus::Ok => Ok(()),
            other => Err(status_to_output_error(other)),
        }
    }
}

impl Drop for OutputProxy {
    fn drop(&mut self) {
        let vtable = unsafe { &*self.handle.vtable };
        unsafe { (vtable.destroy)(self.handle.instance) };
    }
}

unsafe impl Send for OutputProxy {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{Fake, SharedLog};
    use std::path::Path;

    /// Whether an error is the one expected.
    type IsError<E> = fn(&E) -> bool;

    fn calls(log: &SharedLog) -> Vec<String> {
        log.lock().unwrap().calls.clone()
    }

    fn decoder(status: AbiStatus, written: usize) -> (DecoderProxy, SharedLog) {
        let (mut fake, log) = Fake::new(status);
        fake.written = written;
        (unsafe { DecoderProxy::new(fake.decoder(), None) }, log)
    }

    #[test]
    fn a_plugin_decoder_opens_decodes_seeks_and_is_freed() {
        let (mut proxy, log) = decoder(AbiStatus::Ok, 3);
        let info = proxy.open(Path::new("/music/song.x")).unwrap();
        assert_eq!((info.sample_rate, info.channels, info.duration_ms), (44_100, 2, 1_000));
        assert_eq!(proxy.info().bits_per_sample, 16);
        let mut out = [0.0f32; 8];
        assert_eq!(proxy.next_frame(&mut out).unwrap(), 3);
        assert_eq!(&out[..4], &[0.5, 0.5, 0.5, 0.0]);
        proxy.seek(Duration::from_millis(1_500)).unwrap();
        assert_eq!(calls(&log), ["open /music/song.x", "next_frame 8", "seek 1500"]);
        drop(proxy);
        assert!(log.lock().unwrap().destroyed);
    }

    #[test]
    fn a_plugin_decoder_never_says_it_wrote_more_than_fit() {
        let (mut proxy, _) = decoder(AbiStatus::Ok, 1_000);
        let mut out = [0.0f32; 4];
        assert_eq!(proxy.next_frame(&mut out).unwrap(), 4);
    }

    #[test]
    fn a_plugin_decoder_at_its_end_gives_nothing_more() {
        let (mut proxy, _) = decoder(AbiStatus::EndOfStream, 0);
        assert_eq!(proxy.next_frame(&mut [0.0; 4]).unwrap(), 0);
        assert!(matches!(proxy.seek(Duration::ZERO), Err(DecodeError::EndOfStream)));
    }

    #[test]
    fn every_plugin_decoder_status_is_its_error() {
        let cases: [(AbiStatus, IsError<DecodeError>); 5] = [
            (AbiStatus::IoError, |e| matches!(e, DecodeError::IoError(_))),
            (AbiStatus::CorruptStream, |e| matches!(e, DecodeError::CorruptStream(_))),
            (AbiStatus::SeekUnsupported, |e| matches!(e, DecodeError::SeekUnsupported)),
            (AbiStatus::UnsupportedFormat, |e| matches!(e, DecodeError::UnsupportedFormat)),
            // One only an output has: still an error, never a success.
            (AbiStatus::StreamError, |e| matches!(e, DecodeError::UnsupportedFormat)),
        ];
        for (status, expected) in cases {
            let (mut proxy, _) = decoder(status, 0);
            assert!(expected(&proxy.open(Path::new("a")).unwrap_err()), "{status:?} open");
            assert!(expected(&proxy.next_frame(&mut [0.0; 2]).unwrap_err()), "{status:?} next_frame");
            assert!(expected(&proxy.seek(Duration::ZERO).unwrap_err()), "{status:?} seek");
        }
    }

    #[test]
    fn a_plugin_effect_processes_resets_and_is_freed() {
        let (fake, log) = Fake::new(AbiStatus::Ok);
        let mut proxy = unsafe { DspProxy::new(fake.dsp(), None) };
        assert_eq!(proxy.name(), "Fake");
        let mut samples = [0.1f32, -0.2, 0.3, -0.4];
        proxy.process(&mut samples, 2);
        assert_eq!(samples, [0.2, -0.4, 0.6, -0.8]);
        proxy.reset();
        assert_eq!(calls(&log), ["process 4 2", "reset"]);
        drop(proxy);
        assert!(log.lock().unwrap().destroyed);
    }

    #[test]
    fn a_plugin_effects_name_is_cut_to_fit_and_read_as_best_it_can_be() {
        let (mut fake, _) = Fake::new(AbiStatus::Ok);
        // Longer than the 64 bytes asked for, saying so, and not UTF-8.
        fake.name = b"\xffEffect with a very long name, far longer than any menu would want";
        let proxy = unsafe { DspProxy::new(fake.dsp(), None) };
        assert!(proxy.name().starts_with("\u{fffd}Effect with"));
        assert_eq!(proxy.name().chars().count(), 64);
    }

    #[test]
    fn a_plugin_output_plays_and_is_freed() {
        let (fake, log) = Fake::new(AbiStatus::Ok);
        let mut proxy = unsafe { OutputProxy::new(fake.output(), None) };
        proxy.configure(48_000, 2).unwrap();
        proxy.write(&[0.0; 6]).unwrap();
        assert_eq!(calls(&log), ["configure 48000 2", "write 6"]);
        // What the trait leaves to sinks that can, this one can't.
        assert_eq!((proxy.free_samples(), proxy.queued_samples(), proxy.underruns()), (None, 0, 0));
        assert!(!proxy.set_volume(0.5));
        proxy.flush();
        proxy.finish();
        drop(proxy);
        assert!(log.lock().unwrap().destroyed);
    }

    #[test]
    fn every_plugin_output_status_is_its_error() {
        let cases: [(AbiStatus, IsError<OutputError>); 3] = [
            (AbiStatus::DeviceUnavailable, |e| matches!(e, OutputError::DeviceUnavailable(_))),
            (AbiStatus::StreamError, |e| matches!(e, OutputError::StreamError(_))),
            (AbiStatus::CorruptStream, |e| matches!(e, OutputError::UnsupportedConfig { .. })),
        ];
        for (status, expected) in cases {
            let (fake, _) = Fake::new(status);
            let mut proxy = unsafe { OutputProxy::new(fake.output(), None) };
            assert!(expected(&proxy.configure(44_100, 2).unwrap_err()), "{status:?} configure");
            assert!(expected(&proxy.write(&[0.0]).unwrap_err()), "{status:?} write");
        }
    }
}
