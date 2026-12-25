//! The cover image of the exported files. FFmpeg writes the sound and the texts;
//! the image is added to the finished file.

use std::{
    fs::{File, OpenOptions},
    io::{BufReader, Seek},
    path::Path,
};

use lofty::{
    config::{ParseOptions, WriteOptions},
    file::AudioFile,
    flac::FlacFile,
    iff::aiff::AiffFile,
    mp4::Mp4File,
    mpeg::MpegFile,
    ogg::{OggPictureStorage, OpusFile, VorbisFile},
    picture::{MimeType, Picture as Image, PictureType},
};
use ns_core::Info;

use crate::{Format, MediaError, Picture, Reader};

/// In bytes. Podcast stores ask for far less, and FLAC files cannot hold more
/// than 16 MiB.
const HEAVIEST: u64 = 10 << 20;

/// An image to put in a file.
pub struct Cover {
    path: String,
    image: Image,
}

fn failure(path: &str, error: impl std::fmt::Display) -> MediaError {
    MediaError::Cover {
        path: path.to_owned(),
        error: error.to_string(),
    }
}

impl Cover {
    /// Reads a JPEG or PNG image.
    pub fn read(path: &str) -> Result<Self, MediaError> {
        let failed = |error: &dyn std::fmt::Display| failure(path, error);
        let mut file = File::open(path).map_err(|error| failed(&error))?;
        let size = file.metadata().map_err(|error| failed(&error))?.len();
        if size > HEAVIEST {
            return Err(failed(&"it is larger than 10 MB"));
        }
        let mut image = Image::from_reader(&mut file).map_err(|error| failed(&error))?;
        if !matches!(image.mime_type(), Some(MimeType::Jpeg | MimeType::Png)) {
            return Err(failed(&"it is neither a JPEG nor a PNG image"));
        }
        image.set_pic_type(PictureType::CoverFront);
        Ok(Self {
            path: path.to_owned(),
            image,
        })
    }

    /// The one to write in a file of this format, if any.
    pub(crate) fn wanted(format: Format, info: &Info) -> Result<Option<Self>, MediaError> {
        (format.keeps_cover() && !info.cover.is_empty())
            .then(|| Self::read(&info.cover))
            .transpose()
    }

    /// Adds the image to a finished file, whose sound and texts stay as they
    /// are.
    pub(crate) fn write(self, format: Format, file: &Path) -> Result<(), MediaError> {
        let Self { path, image } = self;
        add(image, format, file).map_err(|error| failure(&path, error))
    }
}

/// Reads a file as `$kind`, changes it and writes it back.
macro_rules! change {
    ($file:ident, $kind:ty, |$content:ident| $change:expr) => {{
        let options = ParseOptions::new().read_properties(false);
        let mut $content = <$kind>::read_from(&mut BufReader::new(&$file), options)?;
        $change;
        $file.rewind()?;
        $content.save_to(&mut $file, WriteOptions::default())?;
    }};
}

fn add(image: Image, format: Format, path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut file = OpenOptions::new().read(true).write(true).open(path)?;
    match format {
        Format::Mp3 => change!(file, MpegFile, |content| {
            let mut tag = content.remove_id3v2().unwrap_or_default();
            tag.insert_picture(image);
            content.set_id3v2(tag);
        }),
        Format::Aiff => change!(file, AiffFile, |content| {
            let mut tag = content.remove_id3v2().unwrap_or_default();
            tag.insert_picture(image);
            content.set_id3v2(tag);
        }),
        Format::M4a => change!(file, Mp4File, |content| {
            let mut tag = content.remove_ilst().unwrap_or_default();
            tag.insert_picture(image);
            content.set_ilst(tag);
        }),
        Format::Flac => change!(file, FlacFile, |content| {
            content.insert_picture(image, None)?;
        }),
        Format::Ogg => change!(file, VorbisFile, |content| {
            content.vorbis_comments_mut().insert_picture(image, None)?;
        }),
        Format::Opus => change!(file, OpusFile, |content| {
            content.vorbis_comments_mut().insert_picture(image, None)?;
        }),
        // It has no usual place for it.
        Format::Wav => {}
    }
    Ok(())
}

/// The image at `path`, shrunk to fit in a square of `side`, with its real
/// width and height.
pub fn cover_preview(path: &str, side: u32) -> Result<(Picture, u32, u32), MediaError> {
    // Else a video would do.
    Cover::read(path)?;
    let mut reader = Reader::open(Path::new(path)).map_err(|error| failure(path, error))?;
    let (width, height) = (reader.info().width, reader.info().height);
    let picture = reader.picture(0.0, side, side);
    Ok((picture.map_err(|e| failure(path, e))?, width, height))
}
