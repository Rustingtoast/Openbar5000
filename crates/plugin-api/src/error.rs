//! What can go wrong decoding a song or playing it out.

use std::fmt;

/// Why a [`crate::Decoder`] couldn't do what it was asked.
#[derive(Debug)]
pub enum DecodeError {
    /// The file isn't in a format this decoder reads.
    UnsupportedFormat,
    /// The file couldn't be read (missing, no permission, a failing disk).
    IoError(String),
    /// The file is in a format this decoder reads, but damaged.
    CorruptStream(String),
    /// Nothing more to decode.
    EndOfStream,
    /// The stream can't seek (a live stream, say).
    SeekUnsupported,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnsupportedFormat => write!(f, "unsupported audio format"),
            Self::IoError(msg) => write!(f, "io error: {msg}"),
            Self::CorruptStream(msg) => write!(f, "corrupt stream: {msg}"),
            Self::EndOfStream => write!(f, "end of stream"),
            Self::SeekUnsupported => write!(f, "seeking is not supported by this decoder"),
        }
    }
}

impl std::error::Error for DecodeError {}

/// Why a [`crate::OutputSink`] couldn't do what it was asked.
#[derive(Debug)]
pub enum OutputError {
    /// The sound device isn't there (unplugged, or taken by another
    /// program in exclusive mode).
    DeviceUnavailable(String),
    /// The device can't play this format.
    UnsupportedConfig {
        /// The sample rate asked for, in Hz.
        sample_rate: u32,
        /// The number of channels asked for.
        channels: u16,
    },
    /// The device failed while playing.
    StreamError(String),
}

impl fmt::Display for OutputError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DeviceUnavailable(msg) => write!(f, "output device unavailable: {msg}"),
            Self::UnsupportedConfig {
                sample_rate,
                channels,
            } => {
                write!(
                    f,
                    "unsupported output config: {sample_rate}Hz x{channels}ch"
                )
            }
            Self::StreamError(msg) => write!(f, "output stream error: {msg}"),
        }
    }
}

impl std::error::Error for OutputError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_error_says_what_went_wrong() {
        let decode = [
            (DecodeError::UnsupportedFormat, "unsupported audio format"),
            (DecodeError::IoError("no such file".into()), "io error: no such file"),
            (DecodeError::CorruptStream("bad header".into()), "corrupt stream: bad header"),
            (DecodeError::EndOfStream, "end of stream"),
            (DecodeError::SeekUnsupported, "seeking is not supported by this decoder"),
        ];
        for (error, says) in decode {
            assert_eq!(error.to_string(), says);
            let _: &dyn std::error::Error = &error;
        }
        let output = [
            (OutputError::DeviceUnavailable("unplugged".into()), "output device unavailable: unplugged"),
            (
                OutputError::UnsupportedConfig { sample_rate: 384_000, channels: 9 },
                "unsupported output config: 384000Hz x9ch",
            ),
            (OutputError::StreamError("lost".into()), "output stream error: lost"),
        ];
        for (error, says) in output {
            assert_eq!(error.to_string(), says);
            let _: &dyn std::error::Error = &error;
        }
    }
}
