//! What went wrong, in the language of the interface. The error log and the
//! command line keep the English of the errors themselves.

use std::io::{self, ErrorKind};

use ns_audio::{AudioError, DeviceError};
use ns_core::{GraphError, ProjectError};
use ns_media::{CoverFault, MediaError, Place, SourceError};
use rust_i18n::t;

pub trait Translate {
    /// What to show to the user. What only the system or a library knows is kept
    /// as it is, after a translated sentence.
    fn translated(&self) -> String;
}

impl Translate for io::Error {
    fn translated(&self) -> String {
        let text = match self.kind() {
            ErrorKind::NotFound => t!("error.not_found"),
            ErrorKind::PermissionDenied => t!("error.denied"),
            ErrorKind::AlreadyExists => t!("error.exists"),
            ErrorKind::StorageFull | ErrorKind::QuotaExceeded => t!("error.disk_full"),
            ErrorKind::ReadOnlyFilesystem => t!("error.read_only"),
            ErrorKind::FileTooLarge => t!("error.too_large"),
            ErrorKind::InvalidFilename => t!("error.bad_name"),
            ErrorKind::OutOfMemory => t!("error.memory"),
            // Work of ours that gave no result.
            ErrorKind::Other if self.raw_os_error().is_none() && self.get_ref().is_none() => {
                t!("error.internal")
            }
            _ => t!("error.system", error = self),
        };
        text.into_owned()
    }
}

impl Translate for ns_media::FfmpegError {
    fn translated(&self) -> String {
        let text = match self {
            Self::Other { errno } => return io::Error::from_raw_os_error(*errno).translated(),
            Self::InvalidData => t!("error.not_media"),
            Self::DecoderNotFound | Self::DemuxerNotFound => t!("error.unknown_codec"),
            error => t!("error.ffmpeg", error = error),
        };
        text.into_owned()
    }
}

impl Translate for MediaError {
    fn translated(&self) -> String {
        let text = match self {
            Self::Ffmpeg(error) => return error.translated(),
            Self::Io(error) => return error.translated(),
            Self::Graph(error) => return error.translated(),
            Self::Path => t!("error.name"),
            Self::NoAudio => t!("error.no_audio"),
            Self::NoVideo => t!("error.no_video"),
            Self::NoVideoOutput => t!("export.no_video"),
            Self::SameFile => t!("error.same_file"),
            Self::NoTimestamps => t!("error.no_timestamps"),
            Self::Empty => t!("error.nothing_read"),
            Self::TooLong => t!("file.too_long"),
            Self::Huge => t!("export.huge"),
            Self::Memory => t!("error.memory"),
            Self::UnknownFormat(format) => t!("error.unknown_format", format = format),
            Self::Settings => t!("error.settings"),
            Self::Silent => t!("export.nothing"),
            Self::Cover { path, error } => {
                let what = t!("export.cover", path = path);
                return format!("{what}\n{}", error.translated());
            }
            Self::Interrupted(_) => t!("file.interrupted"),
            Self::Cancelled => t!("error.cancelled"),
            Self::Internal => t!("error.internal"),
        };
        text.into_owned()
    }
}

impl Translate for CoverFault {
    fn translated(&self) -> String {
        let text = match self {
            Self::Io(error) => return error.translated(),
            Self::Media(error) => return error.translated(),
            Self::TooHeavy => t!("error.cover_heavy"),
            Self::WrongKind => t!("error.cover_kind"),
            Self::Other(error) => t!("error.cover_other", error = error),
        };
        text.into_owned()
    }
}

impl Translate for SourceError {
    fn translated(&self) -> String {
        let error = self.error.translated();
        match &self.place {
            Place::File(path) => format!("{path}: {error}"),
            Place::Node(_) => format!("{}: {error}", t!("error.computed_node")),
        }
    }
}

impl Translate for GraphError {
    fn translated(&self) -> String {
        let text = match self {
            Self::Cycle => t!("error.cycle"),
            Self::PortKind => t!("error.port_kind"),
            Self::TooComplex => t!("error.too_complex"),
            // Only in a file that something else changed.
            Self::DuplicateNode(_)
            | Self::UnknownNode(_)
            | Self::UnknownPort(_)
            | Self::InputTaken(_)
            | Self::InputCount(_) => t!("error.bad_graph", error = self),
        };
        text.into_owned()
    }
}

impl Translate for ProjectError {
    fn translated(&self) -> String {
        let text = match self {
            Self::Io(error) => return error.translated(),
            Self::Graph(error) => return error.translated(),
            Self::Json(error) => t!("error.not_project", error = error),
            Self::Version(version) => t!("error.version", version = version),
            Self::Newer(version) => t!("error.newer", version = version),
        };
        text.into_owned()
    }
}

impl Translate for AudioError {
    fn translated(&self) -> String {
        let error = match self {
            Self::NoDevice => return t!("error.no_device").into_owned(),
            Self::Device(error) => error,
        };
        let text = match error.kind() {
            DeviceError::DeviceBusy => t!("error.device_busy"),
            DeviceError::DeviceNotAvailable => t!("error.device_gone"),
            DeviceError::HostUnavailable => t!("error.device_host"),
            DeviceError::PermissionDenied => t!("error.device_denied"),
            DeviceError::UnsupportedConfig => t!("error.device_config"),
            _ => t!("error.system", error = error),
        };
        text.into_owned()
    }
}

#[cfg(test)]
mod tests {
    use ns_core::Port;

    use super::*;

    #[test]
    fn known_errors_are_not_shown_as_they_are() {
        let port = Port { node: 1, port: 2 };
        let cover = |error| MediaError::Cover {
            path: "a.png".into(),
            error,
        };
        let system = |errno| MediaError::Ffmpeg(ns_media::FfmpegError::Other { errno });
        let errors = [
            system(2),
            system(13),
            system(28),
            MediaError::Ffmpeg(ns_media::FfmpegError::InvalidData),
            MediaError::Path,
            MediaError::NoAudio,
            MediaError::NoVideo,
            MediaError::NoVideoOutput,
            MediaError::SameFile,
            MediaError::NoTimestamps,
            MediaError::Empty,
            MediaError::TooLong,
            MediaError::Memory,
            MediaError::Io(ErrorKind::ReadOnlyFilesystem.into()),
            MediaError::Io(ErrorKind::Other.into()),
            MediaError::Graph(GraphError::Cycle),
            MediaError::Graph(GraphError::PortKind),
            MediaError::Graph(GraphError::TooComplex),
            MediaError::UnknownFormat("\"xyz\"".into()),
            MediaError::Settings,
            MediaError::Silent,
            cover(CoverFault::TooHeavy),
            cover(CoverFault::WrongKind),
            cover(MediaError::NoVideo.into()),
            MediaError::Interrupted(ErrorKind::TimedOut.into()),
            MediaError::Internal,
        ];
        // FFmpeg has no texts before it is used.
        let _ = ns_media::load(std::path::Path::new("/no/such/file"), 48_000);
        for error in errors {
            let (raw, text) = (error.to_string(), error.translated());
            assert!(!raw.is_empty() && !text.contains(&raw), "{text}");
            // The name of a text that does not exist.
            assert!(!text.contains("error."), "{text}");
        }
        // What is not known is told after a sentence.
        let odd = GraphError::UnknownPort(port);
        assert_eq!(odd.translated(), t!("error.bad_graph", error = odd));
        let bug = MediaError::Ffmpeg(ns_media::FfmpegError::Bug);
        assert_eq!(bug.translated(), t!("error.ffmpeg", error = bug));
    }

    #[test]
    fn the_same_reason_is_told_whoever_finds_it() {
        let missing = t!("error.not_found");
        let system = || io::Error::from(ErrorKind::NotFound);
        assert_eq!(ProjectError::Io(system()).translated(), missing);
        assert_eq!(MediaError::Io(system()).translated(), missing);
        let ffmpeg = ns_media::FfmpegError::Other { errno: 2 };
        assert_eq!(MediaError::Ffmpeg(ffmpeg).translated(), missing);
        let error = SourceError {
            place: Place::File("a.wav".into()),
            error: MediaError::Ffmpeg(ffmpeg),
        };
        assert_eq!(error.translated(), format!("a.wav: {missing}"));
    }
}
