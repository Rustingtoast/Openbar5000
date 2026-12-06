//! Playing audio out: through the system's sound devices ([`CpalSink`]),
//! and listing them.

/// How much room, in a track's own samples, the output must always be able
/// to offer: two of the pipeline's chunks (see `pipeline`) -- one to write,
/// and the converter's own buffering besides. Only tracks far smaller than
/// the output need more than the usual 0.3 s for it (8 kHz mono on a 48 kHz
/// stereo device: about a second of it).
pub(crate) const WRITE_ROOM: usize = 2 * crate::pipeline::CHUNK_SAMPLES;

mod convert;
mod cpal_sink;
#[cfg(windows)]
mod device_watch;
#[cfg(target_os = "linux")]
mod realtime;

pub use cpal_sink::{default_output_device, output_devices, CpalSink, OutputDeviceInfo};
#[cfg(windows)]
pub(crate) use device_watch::DeviceWatch;
