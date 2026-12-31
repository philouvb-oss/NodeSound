//! The cover image of the exported files. FFmpeg writes the sound and the texts;
//! the image is added to the finished file.

use std::{
    fs::{File, OpenOptions},
    io::{self, BufReader, Seek},
    path::Path,
};

use ffmpeg_next::{
    self as ffmpeg, Dictionary, Packet, Rational, codec, encoder, format::Pixel, frame,
    software::scaling,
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

/// Largest side of a cover taken from a video, in pixels: podcast stores take no
/// more.
const LARGEST: u32 = 3000;

/// A part of a picture, in its pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Square {
    pub x: f64,
    pub y: f64,
    pub side: f64,
}

/// An image to put in a file.
pub struct Cover {
    path: String,
    image: Image,
}

/// Why an image cannot be used as a cover.
#[derive(Debug, thiserror::Error)]
pub enum CoverFault {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("it is larger than 10 MB")]
    TooHeavy,
    #[error("it is neither a JPEG nor a PNG image")]
    WrongKind,
    /// It cannot be shown.
    #[error(transparent)]
    Media(Box<MediaError>),
    #[error("{0}")]
    Other(String),
}

impl From<MediaError> for CoverFault {
    fn from(error: MediaError) -> Self {
        Self::Media(Box::new(error))
    }
}

/// The fault of a tag that could not be written, which may be that of the disk.
fn tag_fault(error: Box<dyn std::error::Error>) -> CoverFault {
    let mut cause: Option<&dyn std::error::Error> = Some(&*error);
    while let Some(found) = cause {
        let system = found.downcast_ref::<io::Error>();
        if let Some(code) = system.and_then(io::Error::raw_os_error) {
            return io::Error::from_raw_os_error(code).into();
        }
        cause = found.source();
    }
    CoverFault::Other(error.to_string())
}

fn failure(path: &str, error: impl Into<CoverFault>) -> MediaError {
    MediaError::Cover {
        path: path.to_owned(),
        error: error.into(),
    }
}

impl Cover {
    /// Reads a JPEG or PNG image.
    pub fn read(path: &str) -> Result<Self, MediaError> {
        let mut file = File::open(path).map_err(|error| failure(path, error))?;
        let size = file.metadata().map_err(|error| failure(path, error))?.len();
        if size > HEAVIEST {
            return Err(failure(path, CoverFault::TooHeavy));
        }
        let mut image = Image::from_reader(&mut file)
            .map_err(|error| failure(path, tag_fault(error.into())))?;
        if !matches!(image.mime_type(), Some(MimeType::Jpeg | MimeType::Png)) {
            return Err(failure(path, CoverFault::WrongKind));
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
        add(image, format, file).map_err(|error| failure(&path, tag_fault(error)))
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

/// The part of the picture shown at `time` in a video, as a JPEG image.
pub fn cover_from_video(video: &Path, time: f64, part: Square) -> Result<Vec<u8>, MediaError> {
    let mut reader = Reader::open(video)?;
    let picture = reader.picture(time, u32::MAX, u32::MAX)?;
    jpeg(&picture, part)
}

fn jpeg(picture: &Picture, part: Square) -> Result<Vec<u8>, MediaError> {
    let shorter = picture.width.min(picture.height);
    // `as` turns what is negative into zero.
    let side = (part.side.round() as usize).clamp(1, shorter.max(1));
    let x = (part.x.round() as usize).min(picture.width - side);
    let y = (part.y.round() as usize).min(picture.height - side);

    let from = side as u32;
    let mut cut = frame::Video::new(Pixel::RGB24, from, from);
    let stride = cut.stride(0);
    let lines = cut.data_mut(0).chunks_mut(stride);
    for (line, row) in lines.zip(picture.rgb.chunks(picture.width * 3).skip(y).take(side)) {
        line[..side * 3].copy_from_slice(&row[x * 3..][..side * 3]);
    }
    // Even, as the colours are kept for squares of four pixels.
    let to = (from.min(LARGEST) & !1).max(2);
    let format = Pixel::YUVJ420P;
    let flags = scaling::Flags::BICUBIC;
    let mut scaler = scaling::Context::get(Pixel::RGB24, from, from, format, to, to, flags)?;
    let mut image = frame::Video::empty();
    scaler.run(&cut, &mut image)?;
    image.set_pts(Some(0));

    let codec = encoder::find(codec::Id::MJPEG).ok_or(ffmpeg::Error::EncoderNotFound)?;
    let mut context = codec::context::Context::new_with_codec(codec)
        .encoder()
        .video()?;
    context.set_width(to);
    context.set_height(to);
    context.set_format(format);
    context.set_time_base(Rational::new(1, 25));
    // The finest there is, whatever the size of the file.
    let mut options = Dictionary::new();
    options.set("qmin", "2");
    options.set("qmax", "2");
    let mut encoder = context.open_as_with(codec, options)?;
    encoder.send_frame(&image)?;
    encoder.send_eof()?;
    let mut packet = Packet::empty();
    encoder.receive_packet(&mut packet)?;
    Ok(packet.data().ok_or(MediaError::Empty)?.to_vec())
}
