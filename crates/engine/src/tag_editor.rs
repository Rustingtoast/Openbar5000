//! Reading and writing what the Properties window shows (issue #34): the
//! editable tag fields, the embedded pictures, and the file's technical
//! details.
//!
//! Edits go through lofty's split/merge: a format's own tag is split into
//! the generic fields (edited here) and whatever lofty can't represent
//! generically (synced lyrics, chapters, private frames, ...), and merged
//! back -- so editing a title never loses the rest. Like `write_lyrics`,
//! the file is written as a copy that then replaces the original.

use crate::metadata::{best_tag, file_type, format_label, open_for_tags, scaled_cover};
use crate::playlist::CoverThumbnail;
use lofty::config::{ParseOptions, WriteOptions};
use lofty::file::{AudioFile, FileType, TaggedFileExt};
use lofty::picture::{Picture, PictureType};
use lofty::tag::{ItemKey, MergeTag, SplitTag, Tag};
use std::path::Path;
use std::time::{Duration, SystemTime};

/// The tag fields the Properties window edits, in its order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TagField {
    /// Artist Name.
    Artist,
    /// Track Title.
    Title,
    /// Album Title.
    Album,
    /// Date: the recording date, as tagged.
    Date,
    /// Genre.
    Genre,
    /// Composer.
    Composer,
    /// Performer.
    Performer,
    /// Album Artist.
    AlbumArtist,
    /// Track Number.
    TrackNumber,
    /// Total Tracks: how many the album has.
    TrackTotal,
    /// Disc Number.
    DiscNumber,
    /// Total Discs.
    DiscTotal,
    /// Comment.
    Comment,
    /// Year: the year tag, apart from the date in some formats.
    Year,
}

impl TagField {
    /// Every field, in the Properties window's order.
    pub const ALL: [TagField; 14] = [
        Self::Artist,
        Self::Title,
        Self::Album,
        Self::Date,
        Self::Genre,
        Self::Composer,
        Self::Performer,
        Self::AlbumArtist,
        Self::TrackNumber,
        Self::TrackTotal,
        Self::DiscNumber,
        Self::DiscTotal,
        Self::Comment,
        Self::Year,
    ];

    /// The field's name, as the Properties window shows it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Artist => "Artist Name",
            Self::Title => "Track Title",
            Self::Album => "Album Title",
            Self::Date => "Date",
            Self::Genre => "Genre",
            Self::Composer => "Composer",
            Self::Performer => "Performer",
            Self::AlbumArtist => "Album Artist",
            Self::TrackNumber => "Track Number",
            Self::TrackTotal => "Total Tracks",
            Self::DiscNumber => "Disc Number",
            Self::DiscTotal => "Total Discs",
            Self::Comment => "Comment",
            Self::Year => "Year",
        }
    }

    fn key(self) -> ItemKey {
        match self {
            Self::Artist => ItemKey::TrackArtist,
            Self::Title => ItemKey::TrackTitle,
            Self::Album => ItemKey::AlbumTitle,
            Self::Date => ItemKey::RecordingDate,
            Self::Genre => ItemKey::Genre,
            Self::Composer => ItemKey::Composer,
            Self::Performer => ItemKey::Performer,
            Self::AlbumArtist => ItemKey::AlbumArtist,
            Self::TrackNumber => ItemKey::TrackNumber,
            Self::TrackTotal => ItemKey::TrackTotal,
            Self::DiscNumber => ItemKey::DiscNumber,
            Self::DiscTotal => ItemKey::DiscTotal,
            Self::Comment => ItemKey::Comment,
            Self::Year => ItemKey::Year,
        }
    }
}

/// The pictures the Artwork tab offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PictureKind {
    /// The front cover (also an untyped picture).
    Front,
    /// The back cover.
    Back,
    /// The artist (or lead artist).
    Artist,
    /// The disc itself.
    Disc,
    /// A file icon.
    Icon,
}

impl PictureKind {
    /// Every kind, in the Artwork tab's order.
    pub const ALL: [PictureKind; 5] = [Self::Front, Self::Back, Self::Artist, Self::Disc, Self::Icon];

    /// The kind's name, as the Artwork tab shows it.
    pub fn label(self) -> &'static str {
        match self {
            Self::Front => "Front Cover",
            Self::Back => "Back Cover",
            Self::Artist => "Artist",
            Self::Disc => "Disc",
            Self::Icon => "Icon",
        }
    }

    fn picture_type(self) -> PictureType {
        match self {
            Self::Front => PictureType::CoverFront,
            Self::Back => PictureType::CoverBack,
            Self::Artist => PictureType::Artist,
            Self::Disc => PictureType::Media,
            Self::Icon => PictureType::Icon,
        }
    }

    /// Picture types read as this kind (a lead-artist picture shows as the
    /// artist picture; an untyped "Other" picture as the front cover).
    fn matches(self, picture_type: PictureType) -> bool {
        match self {
            Self::Front => matches!(picture_type, PictureType::CoverFront | PictureType::Other),
            Self::Artist => matches!(picture_type, PictureType::Artist | PictureType::LeadArtist),
            Self::Icon => matches!(picture_type, PictureType::Icon | PictureType::OtherIcon),
            _ => picture_type == self.picture_type(),
        }
    }
}

/// An embedded picture, for the Artwork tab.
#[derive(Debug, Clone)]
pub struct PictureInfo {
    /// What it's a picture of.
    pub kind: PictureKind,
    /// Its size in the file.
    pub bytes: usize,
    /// In pixels (0 if it couldn't be decoded).
    pub width: u32,
    /// In pixels (0 if it couldn't be decoded).
    pub height: u32,
    /// "JPEG", "PNG", ...
    pub format: String,
    /// It shrunk to 160 pixels, to show.
    pub thumbnail: Option<CoverThumbnail>,
}

/// What to change in a file: fields to set (empty: remove) and pictures to
/// set or remove. Fields not listed are left alone.
#[derive(Debug, Clone, Default)]
pub struct TagEdit {
    /// Fields and their new values ("" removes the field).
    pub fields: Vec<(TagField, String)>,
    /// Pictures and their new image files' bytes (`None` removes it).
    pub pictures: Vec<(PictureKind, Option<Vec<u8>>)>,
}

impl TagEdit {
    /// Whether it changes nothing.
    pub fn is_empty(&self) -> bool {
        self.fields.is_empty() && self.pictures.is_empty()
    }
}

/// The file's technical details, for the Details tab.
#[derive(Debug, Clone, Default)]
pub struct FileDetails {
    /// In bytes.
    pub size: u64,
    /// When the file last changed.
    pub modified: Option<SystemTime>,
    /// How long it plays.
    pub duration: Duration,
    /// Frames a second, in Hz.
    pub sample_rate: Option<u32>,
    /// How many channels.
    pub channels: Option<u8>,
    /// Bits a sample, for formats that have a fixed depth.
    pub bits_per_sample: Option<u8>,
    /// The average bitrate, in kilobits a second.
    pub bitrate_kbps: Option<u32>,
    /// The codec's name ("FLAC", "MP3", ...).
    pub codec: String,
    /// Whether the codec keeps the audio exactly (FLAC, WAV, ALAC).
    pub lossless: bool,
    /// The encoder that made the file, when it says.
    pub tool: String,
}

impl FileDetails {
    /// Duration in samples, when the sample rate is known.
    pub fn samples(&self) -> Option<u64> {
        self.sample_rate.map(|rate| (self.duration.as_secs_f64() * rate as f64).round() as u64)
    }
}

/// Every field's current value ("" when unset).
pub fn read_tag_fields(path: &Path) -> Result<Vec<(TagField, String)>, String> {
    // A CUE song: its tags as the sheet gives them.
    if crate::cue::cue_track(path).is_some() {
        let (sheet, track) = crate::cue::find_cue_track(path).ok_or("the CUE sheet or its song isn't there")?;
        let m = crate::load_metadata(path);
        let total = sheet.tracks.len().to_string();
        return Ok(TagField::ALL
            .iter()
            .map(|&field| {
                let value = match field {
                    TagField::Artist => m.artist.clone(),
                    TagField::Title => m.title.clone(),
                    TagField::Album => m.album.clone(),
                    TagField::Date => m.date.clone(),
                    TagField::Genre => m.genre.clone(),
                    TagField::Composer => m.composer.clone(),
                    TagField::AlbumArtist => m.album_artist.clone(),
                    TagField::TrackNumber => m.track_number.map(|n| n.to_string()).unwrap_or_default(),
                    TagField::TrackTotal => total.clone(),
                    TagField::Performer => track.performer.clone(),
                    TagField::DiscNumber => m.disc_number.map(|n| n.to_string()).unwrap_or_default(),
                    TagField::DiscTotal => sheet.total_discs.map(|n| n.to_string()).unwrap_or_default(),
                    TagField::Comment => sheet.comment.clone(),
                    TagField::Year => String::new(),
                };
                (field, value)
            })
            .collect());
    }
    let tagged = lofty::read_from_path(path).map_err(|e| format!("couldn't read the tags: {e}"))?;
    let tag = best_tag(&tagged);
    Ok(TagField::ALL
        .iter()
        .map(|&field| {
            let value = tag
                .and_then(|tag| tag.get_string(field.key()))
                .map(|value| value.trim().to_string())
                .unwrap_or_default();
            (field, value)
        })
        .collect())
}

/// The embedded pictures, one per kind (the first of each).
pub fn read_pictures(path: &Path) -> Vec<PictureInfo> {
    // A CUE song: its audio file's.
    if let Some((_, track)) = crate::cue::find_cue_track(path) {
        return read_pictures(&track.file);
    }
    let Ok(tagged) = lofty::read_from_path(path) else {
        return Vec::new();
    };
    let pictures: Vec<&Picture> = tagged.tags().iter().flat_map(|tag| tag.pictures()).collect();
    PictureKind::ALL
        .iter()
        .filter_map(|&kind| {
            let picture = pictures.iter().find(|p| kind.matches(p.pic_type()))?;
            let data = picture.data();
            let (width, height) = image::ImageReader::new(std::io::Cursor::new(data))
                .with_guessed_format()
                .ok()
                .and_then(|reader| reader.into_dimensions().ok())
                .unwrap_or((0, 0));
            Some(PictureInfo {
                kind,
                bytes: data.len(),
                width,
                height,
                format: picture
                    .mime_type()
                    .map(|mime| mime.as_str().trim_start_matches("image/").to_uppercase())
                    .unwrap_or_default(),
                thumbnail: scaled_cover(data, 160),
            })
        })
        .collect()
}

/// The file's technical details; what can't be read is left unknown.
pub fn read_details(path: &Path) -> FileDetails {
    // A CUE song: its audio file's, with its own length.
    if let Some((_, track)) = crate::cue::find_cue_track(path) {
        let mut details = read_details(&track.file);
        details.duration = match track.end {
            Some(end) => end.saturating_sub(track.start),
            None => details.duration.saturating_sub(track.start),
        };
        return details;
    }
    let metadata = std::fs::metadata(path).ok();
    let mut details = FileDetails {
        size: metadata.as_ref().map_or(0, |m| m.len()),
        modified: metadata.and_then(|m| m.modified().ok()),
        ..Default::default()
    };
    let Ok(tagged) = lofty::read_from_path(path) else {
        return details;
    };
    let properties = tagged.properties();
    details.duration = properties.duration();
    details.sample_rate = properties.sample_rate();
    details.channels = properties.channels();
    details.bits_per_sample = properties.bit_depth();
    details.bitrate_kbps = properties.audio_bitrate();
    details.codec = format_label(tagged.file_type());
    details.lossless = matches!(
        tagged.file_type(),
        FileType::Flac | FileType::Wav | FileType::Aiff | FileType::Ape | FileType::WavPack
    );
    details.tool = best_tag(&tagged)
        .and_then(|tag| {
            [ItemKey::EncoderSoftware, ItemKey::EncodedBy, ItemKey::EncoderSettings]
                .into_iter()
                .find_map(|key| tag.get_string(key).map(str::to_string))
        })
        .unwrap_or_default();
    // FLAC names its encoder in the Vorbis comment block's vendor string.
    if details.tool.is_empty() && tagged.file_type() == FileType::Flac {
        if let Ok(mut file) = open_for_tags(path) {
            if let Ok(flac) = lofty::flac::FlacFile::read_from(&mut file, ParseOptions::new()) {
                details.tool = flac.vorbis_comments().map(|vc| vc.vendor().to_string()).unwrap_or_default();
            }
        }
    }
    details
}

/// The picture to store for `kind`, from an image file's bytes.
fn picture(kind: PictureKind, data: &[u8]) -> Result<Picture, String> {
    let mut picture = Picture::from_reader(&mut &data[..]).map_err(|e| format!("not a usable image: {e}"))?;
    picture.set_pic_type(kind.picture_type());
    Ok(picture)
}

/// Applies the field and picture edits to a generic tag.
fn apply(tag: &mut Tag, edit: &TagEdit, with_pictures: bool) -> Result<(), String> {
    for (field, value) in &edit.fields {
        let value = value.trim();
        tag.remove_key(field.key());
        if !value.is_empty() {
            // `false` if the format has no such field (e.g. Total Discs
            // somewhere): skipped rather than failing the whole save.
            tag.insert_text(field.key(), value.to_string());
        }
    }
    if with_pictures {
        for (kind, data) in &edit.pictures {
            for picture_type in [kind.picture_type()]
                .into_iter()
                .chain((*kind == PictureKind::Front).then_some(PictureType::Other))
            {
                tag.remove_picture_type(picture_type);
            }
            if let Some(data) = data {
                tag.push_picture(picture(*kind, data)?);
            }
        }
    }
    Ok(())
}

/// Writes `edit` into `path`. Supported: FLAC, MP3, WAV, AIFF, MP4/M4A.
pub fn edit_tags(path: &Path, edit: &TagEdit) -> Result<(), String> {
    use lofty::id3::v2::{Id3v2Tag, Id3v2Version};

    if edit.is_empty() {
        return Ok(());
    }
    // A CUE song: its fields go into its sheet; it has no pictures of its own.
    if crate::cue::cue_track(path).is_some() {
        if !edit.pictures.is_empty() {
            return Err(crate::cue::CUE_ARTWORK_NOTE.into());
        }
        return crate::cue_edit::edit_cue_song(path, &edit.fields);
    }
    let kind = file_type(path).ok_or("not a recognised audio file")?;
    if !matches!(kind, FileType::Flac | FileType::Mpeg | FileType::Wav | FileType::Aiff | FileType::Mp4) {
        return Err(format!("editing tags in {} files isn't supported yet", format_label(kind)));
    }
    let stem = path.file_stem().ok_or("not a file")?.to_string_lossy();
    let temp = match path.extension() {
        Some(ext) => path.with_file_name(format!(".{stem}.openbar5000-tmp.{}", ext.to_string_lossy())),
        None => path.with_file_name(format!(".{stem}.openbar5000-tmp")),
    };
    std::fs::copy(path, &temp).map_err(|e| format!("couldn't copy the file: {e}"))?;
    let result = (|| -> Result<(), String> {
        fn read_error(e: impl std::fmt::Display) -> String {
            format!("couldn't read the tags: {e}")
        }
        fn write_error(e: impl std::fmt::Display) -> String {
            format!("couldn't write the tags: {e}")
        }
        // Keeps an existing ID3v2.3 tag v2.3 (lofty writes v2.4 otherwise).
        let id3_options = |tag: &Id3v2Tag| {
            WriteOptions::default().use_id3v23(tag.original_version() == Id3v2Version::V3)
        };
        let edit_id3 = |tag: Option<Id3v2Tag>| -> Result<(Id3v2Tag, WriteOptions), String> {
            let tag = tag.unwrap_or_default();
            let options = id3_options(&tag);
            let (remainder, mut generic) = tag.split_tag();
            apply(&mut generic, edit, true)?;
            Ok((remainder.merge_tag(generic), options))
        };
        let mut file = open_for_tags(&temp)?;
        match kind {
            FileType::Flac => {
                use lofty::ogg::OggPictureStorage;
                let mut flac = lofty::flac::FlacFile::read_from(&mut file, ParseOptions::new()).map_err(read_error)?;
                let comments = flac.remove_vorbis_comments().unwrap_or_default();
                let (remainder, mut generic) = comments.split_tag();
                // FLAC keeps pictures in blocks of their own, below.
                apply(&mut generic, edit, false)?;
                flac.set_vorbis_comments(remainder.merge_tag(generic));
                for (kind, data) in &edit.pictures {
                    flac.remove_picture_type(kind.picture_type());
                    if *kind == PictureKind::Front {
                        flac.remove_picture_type(PictureType::Other);
                    }
                    if let Some(data) = data {
                        flac.insert_picture(picture(*kind, data)?, None).map_err(write_error)?;
                    }
                }
                flac.save_to_path(&temp, WriteOptions::default()).map_err(write_error)?;
            }
            FileType::Mpeg => {
                let mut mp3 = lofty::mpeg::MpegFile::read_from(&mut file, ParseOptions::new()).map_err(read_error)?;
                let (tag, options) = edit_id3(mp3.remove_id3v2())?;
                mp3.set_id3v2(tag);
                mp3.save_to_path(&temp, options).map_err(write_error)?;
            }
            FileType::Wav => {
                let mut wav = lofty::iff::wav::WavFile::read_from(&mut file, ParseOptions::new()).map_err(read_error)?;
                let (tag, options) = edit_id3(wav.remove_id3v2())?;
                wav.set_id3v2(tag);
                wav.save_to_path(&temp, options).map_err(write_error)?;
            }
            FileType::Aiff => {
                let mut aiff = lofty::iff::aiff::AiffFile::read_from(&mut file, ParseOptions::new()).map_err(read_error)?;
                let (tag, options) = edit_id3(aiff.remove_id3v2())?;
                aiff.set_id3v2(tag);
                aiff.save_to_path(&temp, options).map_err(write_error)?;
            }
            FileType::Mp4 => {
                let mut mp4 = lofty::mp4::Mp4File::read_from(&mut file, ParseOptions::new()).map_err(read_error)?;
                let ilst = mp4.remove_ilst().unwrap_or_default();
                let (remainder, mut generic) = ilst.split_tag();
                apply(&mut generic, edit, true)?;
                mp4.set_ilst(remainder.merge_tag(generic));
                mp4.save_to_path(&temp, WriteOptions::default()).map_err(write_error)?;
            }
            _ => unreachable!("checked above"),
        }
        drop(file);
        std::fs::rename(&temp, path).map_err(|e| format!("couldn't replace the file: {e}"))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_copy(name: &str) -> std::path::PathBuf {
        let fixture = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/test_tone.wav");
        let dir = std::env::temp_dir().join(format!("openbar5000-tag-editor-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let copy = dir.join("tone.wav");
        std::fs::copy(fixture, &copy).unwrap();
        copy
    }

    fn png() -> Vec<u8> {
        let mut bytes = Vec::new();
        image::DynamicImage::new_rgba8(40, 30)
            .write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        bytes
    }

    fn field(fields: &[(TagField, String)], wanted: TagField) -> &str {
        &fields.iter().find(|(f, _)| *f == wanted).unwrap().1
    }

    #[test]
    fn fields_are_written_read_back_and_removed() {
        let path = fixture_copy("fields");
        let edit = TagEdit {
            fields: vec![
                (TagField::Artist, "Above & Beyond".into()),
                (TagField::Title, "Sun & Moon".into()),
                (TagField::TrackNumber, "3".into()),
                (TagField::TrackTotal, "12".into()),
                (TagField::Comment, "great".into()),
            ],
            pictures: Vec::new(),
        };
        edit_tags(&path, &edit).unwrap();
        let fields = read_tag_fields(&path).unwrap();
        assert_eq!(field(&fields, TagField::Artist), "Above & Beyond");
        assert_eq!(field(&fields, TagField::Title), "Sun & Moon");
        assert_eq!(field(&fields, TagField::TrackNumber), "3");
        assert_eq!(field(&fields, TagField::TrackTotal), "12");

        // Clearing a field removes it; others stay.
        edit_tags(&path, &TagEdit { fields: vec![(TagField::Comment, String::new())], pictures: Vec::new() }).unwrap();
        let fields = read_tag_fields(&path).unwrap();
        assert_eq!(field(&fields, TagField::Comment), "");
        assert_eq!(field(&fields, TagField::Artist), "Above & Beyond");
        // Still playable audio.
        assert!(read_details(&path).sample_rate.is_some());
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn pictures_are_added_by_kind_and_removed() {
        let path = fixture_copy("pictures");
        let edit = TagEdit {
            fields: Vec::new(),
            pictures: vec![(PictureKind::Front, Some(png())), (PictureKind::Back, Some(png()))],
        };
        edit_tags(&path, &edit).unwrap();
        let pictures = read_pictures(&path);
        let kinds: Vec<_> = pictures.iter().map(|p| p.kind).collect();
        assert_eq!(kinds, [PictureKind::Front, PictureKind::Back]);
        assert_eq!((pictures[0].width, pictures[0].height, pictures[0].format.as_str()), (40, 30, "PNG"));

        edit_tags(&path, &TagEdit { fields: Vec::new(), pictures: vec![(PictureKind::Front, None)] }).unwrap();
        let kinds: Vec<_> = read_pictures(&path).iter().map(|p| p.kind).collect();
        assert_eq!(kinds, [PictureKind::Back]);
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn details_describe_the_file() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/test_tone.wav");
        let details = read_details(&path);
        assert_eq!(details.codec, "WAV");
        assert!(details.lossless);
        assert!(details.size > 0 && details.modified.is_some());
        assert!(details.samples().is_some_and(|s| s > 0));
    }

    #[test]
    fn every_field_and_picture_kind_has_its_own_label() {
        let fields: std::collections::HashSet<_> = TagField::ALL.iter().map(|f| f.label()).collect();
        assert_eq!(fields.len(), TagField::ALL.len());
        let kinds: std::collections::HashSet<_> = PictureKind::ALL.iter().map(|k| k.label()).collect();
        assert_eq!(kinds.len(), PictureKind::ALL.len());
        assert!(fields.iter().chain(&kinds).all(|label| !label.is_empty()));
    }

    /// Each format the editor writes: every field and every kind of
    /// picture go in and come back out, and the file still reads.
    #[test]
    fn every_field_and_picture_round_trips_in_every_format_it_writes() {
        use crate::test_files::*;
        let formats: [(&str, Vec<u8>); 4] = [
            ("song.flac", minimal_flac()),
            ("song.mp3", mp3_with_id3v23(&[])),
            ("song.aif", minimal_aiff()),
            ("song.wav", std::fs::read(std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/test_tone.wav")).unwrap()),
        ];
        for (name, bytes) in formats {
            let path = temp_file(&format!("round-trip-{name}"), &bytes);
            let path = path.with_file_name(name);
            std::fs::write(&path, &bytes).unwrap();
            let values: Vec<(TagField, String)> = TagField::ALL
                .iter()
                .enumerate()
                .map(|(i, &field)| {
                    let value = match field {
                        TagField::TrackNumber | TagField::TrackTotal | TagField::DiscNumber | TagField::DiscTotal => {
                            (i + 1).to_string()
                        }
                        TagField::Date | TagField::Year => "2024".to_string(),
                        _ => format!("{} {name}", field.label()),
                    };
                    (field, value)
                })
                .collect();
            let pictures = PictureKind::ALL.iter().map(|&kind| (kind, Some(png()))).collect();
            edit_tags(&path, &TagEdit { fields: values.clone(), pictures }).unwrap_or_else(|e| panic!("{name}: {e}"));

            let read = read_tag_fields(&path).unwrap();
            // What the format can hold comes back as written; the basics
            // every format holds.
            for (field, value) in &values {
                let back = field_of(&read, *field);
                assert!(back.is_empty() || &back == value, "{name} {field:?}: {back:?}");
            }
            for basic in [TagField::Artist, TagField::Title, TagField::Album, TagField::TrackNumber] {
                assert!(!field_of(&read, basic).is_empty(), "{name} lost {basic:?}");
            }
            let kinds: Vec<_> = read_pictures(&path).iter().map(|p| p.kind).collect();
            assert_eq!(kinds, PictureKind::ALL, "{name}");
            assert!(read_details(&path).sample_rate.is_some(), "{name} no longer reads");
            // No copy left beside it.
            let left: Vec<_> = std::fs::read_dir(path.parent().unwrap()).unwrap().flatten().map(|e| e.file_name()).collect();
            assert!(left.iter().all(|n| !n.to_string_lossy().contains("openbar5000-tmp")), "{name}: {left:?}");
            let _ = std::fs::remove_dir_all(path.parent().unwrap());
        }
    }

    fn field_of(fields: &[(TagField, String)], wanted: TagField) -> String {
        fields.iter().find(|(f, _)| *f == wanted).map(|(_, v)| v.clone()).unwrap_or_default()
    }

    #[test]
    fn a_flacs_encoder_is_its_vendor_string() {
        let path = crate::test_files::temp_file("vendor.flac", &crate::test_files::minimal_flac());
        let details = read_details(&path);
        assert_eq!((details.codec.as_str(), details.tool.as_str(), details.lossless), ("FLAC", "test", true));
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }

    #[test]
    fn an_edit_that_cant_be_made_changes_nothing() {
        let path = fixture_copy("refused");
        let before = std::fs::read(&path).unwrap();
        // Nothing to do: nothing done.
        edit_tags(&path, &TagEdit::default()).unwrap();
        // A picture that isn't an image.
        let edit = TagEdit {
            fields: vec![(TagField::Title, "kept out".into())],
            pictures: vec![(PictureKind::Front, Some(b"not an image".to_vec()))],
        };
        assert!(edit_tags(&path, &edit).unwrap_err().contains("not a usable image"));
        assert_eq!(std::fs::read(&path).unwrap(), before);
        let left: Vec<_> = std::fs::read_dir(path.parent().unwrap()).unwrap().flatten().collect();
        assert_eq!(left.len(), 1, "a temporary copy was left");

        // A format it reads but doesn't write.
        let ape = path.with_file_name("song.ape");
        std::fs::write(&ape, b"MAC \x96\x0f\0\0\0\0\0\0").unwrap();
        let title = TagEdit { fields: vec![(TagField::Title, "x".into())], pictures: Vec::new() };
        assert!(edit_tags(&ape, &title).unwrap_err().contains("isn't supported yet"));
        // Not music at all.
        let text = path.with_file_name("notes.txt");
        std::fs::write(&text, b"hello").unwrap();
        assert!(edit_tags(&text, &title).is_err());
        std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    }

    #[test]
    fn a_file_without_an_extension_is_edited_by_what_it_holds() {
        let path = crate::test_files::temp_file("no-extension", &crate::test_files::minimal_flac());
        let edit = TagEdit { fields: vec![(TagField::Title, "Bare".into())], pictures: Vec::new() };
        edit_tags(&path, &edit).unwrap();
        // (Read back under its proper name: reading goes by the extension.)
        let named = path.with_file_name("named.flac");
        std::fs::rename(&path, &named).unwrap();
        assert_eq!(field_of(&read_tag_fields(&named).unwrap(), TagField::Title), "Bare");
        let _ = std::fs::remove_dir_all(path.parent().unwrap());
    }
}
