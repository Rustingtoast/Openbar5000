//! The effects audio goes through before it's heard: the plugins', the
//! equalizer, and the volume, in that order.

mod equalizer;
mod gain;
mod passthrough;

pub use equalizer::{EqualizerDsp, EqualizerSettings, EQ_BANDS_HZ, EQ_BAND_COUNT, EQ_MAX_DB};
pub use gain::GainDsp;
pub use passthrough::PassthroughDsp;
