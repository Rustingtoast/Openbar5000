//! Small music files for the tests, built byte by byte: as little as each
//! format needs to be read and tagged, without fixtures to keep.

/// A minimal FLAC: "fLaC", STREAMINFO, then an empty (last)
/// VORBIS_COMMENT block. Tag reading/writing needs no audio frames.
pub fn minimal_flac() -> Vec<u8> {
    flac_with_comments(&[])
}

/// `minimal_flac` with these Vorbis comments (`NAME=value` fields).
pub fn flac_with_comments(comments: &[&str]) -> Vec<u8> {
    let mut bytes = b"fLaC".to_vec();
    bytes.extend_from_slice(&[0x00, 0x00, 0x00, 34]);
    bytes.extend_from_slice(&[0x10, 0x00, 0x10, 0x00, 0, 0, 0, 0, 0, 0]);
    let packed: u64 = (44_100 << 44) | (1 << 41) | (15 << 36);
    bytes.extend_from_slice(&packed.to_be_bytes());
    bytes.extend_from_slice(&[0; 16]);
    let vendor = b"test";
    let mut block = Vec::new();
    block.extend_from_slice(&(vendor.len() as u32).to_le_bytes());
    block.extend_from_slice(vendor);
    block.extend_from_slice(&(comments.len() as u32).to_le_bytes());
    for comment in comments {
        block.extend_from_slice(&(comment.len() as u32).to_le_bytes());
        block.extend_from_slice(comment.as_bytes());
    }
    let len = block.len() as u32;
    bytes.extend_from_slice(&[0x84, (len >> 16) as u8, (len >> 8) as u8, len as u8]);
    bytes.extend_from_slice(&block);
    bytes
}

/// A minimal MP3 with an ID3v2.3 tag holding `frames` (id, body):
/// the tag, then a few silent MPEG-1 Layer III frames.
pub fn mp3_with_id3v23(frames: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut tag = Vec::new();
    for (id, body) in frames {
        tag.extend_from_slice(id.as_bytes());
        tag.extend_from_slice(&(body.len() as u32).to_be_bytes());
        tag.extend_from_slice(&[0, 0]);
        tag.extend_from_slice(body);
    }
    let size = tag.len() as u32;
    let mut bytes = b"ID3\x03\x00\x00".to_vec();
    bytes.extend_from_slice(&[
        (size >> 21) as u8 & 0x7f,
        (size >> 14) as u8 & 0x7f,
        (size >> 7) as u8 & 0x7f,
        size as u8 & 0x7f,
    ]);
    bytes.extend_from_slice(&tag);
    for _ in 0..8 {
        // 128 kbps, 44.1 kHz, joint stereo: 417-byte frames.
        bytes.extend_from_slice(&[0xFF, 0xFB, 0x90, 0x64]);
        bytes.extend_from_slice(&[0; 413]);
    }
    bytes
}

/// A minimal AIFF: stereo 16-bit 44.1 kHz, a few silent frames.
pub fn minimal_aiff() -> Vec<u8> {
    let frames = 64u32;
    let mut comm = Vec::new();
    comm.extend_from_slice(&2u16.to_be_bytes());
    comm.extend_from_slice(&frames.to_be_bytes());
    comm.extend_from_slice(&16u16.to_be_bytes());
    // 44100 as an 80-bit extended float.
    comm.extend_from_slice(&[0x40, 0x0E, 0xAC, 0x44, 0, 0, 0, 0, 0, 0]);
    let mut ssnd = vec![0u8; 8];
    ssnd.extend(std::iter::repeat_n(0u8, frames as usize * 4));
    let mut body = b"AIFF".to_vec();
    for (id, chunk) in [(b"COMM", comm), (b"SSND", ssnd)] {
        body.extend_from_slice(id);
        body.extend_from_slice(&(chunk.len() as u32).to_be_bytes());
        body.extend_from_slice(&chunk);
    }
    let mut bytes = b"FORM".to_vec();
    bytes.extend_from_slice(&(body.len() as u32).to_be_bytes());
    bytes.extend_from_slice(&body);
    bytes
}

/// A 16-bit PCM WAV of `frames` frames, each channel's sample given by
/// `sample(frame, channel)` (-1.0 to 1.0).
pub fn wav(rate: u32, channels: u16, frames: u32, sample: impl Fn(u32, u16) -> f32) -> Vec<u8> {
    let mut data = Vec::with_capacity(frames as usize * channels as usize * 2);
    for frame in 0..frames {
        for channel in 0..channels {
            let value = (sample(frame, channel).clamp(-1.0, 1.0) * 32_767.0) as i16;
            data.extend_from_slice(&value.to_le_bytes());
        }
    }
    let block = channels * 2;
    let mut bytes = b"RIFF".to_vec();
    bytes.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes()); // PCM
    bytes.extend_from_slice(&channels.to_le_bytes());
    bytes.extend_from_slice(&rate.to_le_bytes());
    bytes.extend_from_slice(&(rate * u32::from(block)).to_le_bytes());
    bytes.extend_from_slice(&block.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&(data.len() as u32).to_le_bytes());
    bytes.extend_from_slice(&data);
    bytes
}

/// `bytes` written to a file named `name` in a folder of its own.
pub fn temp_file(name: &str, bytes: &[u8]) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("openbar5000-{}-{}", name, std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path
}
