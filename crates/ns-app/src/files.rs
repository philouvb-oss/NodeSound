//! Adding files to the graph: chosen, pasted or dropped.

use std::path::{Path, PathBuf};

use eframe::egui::{Pos2, vec2};
use egui_snarl::{InPinId, OutPinId, Snarl};
use ns_core::NodeKind;

use crate::{
    convert::EditorNode,
    viewer::{MEDIA_EXTENSIONS, VIDEO_EXTENSIONS},
};

/// From the top of a node to that of the next one below.
const AUDIO_STEP: f32 = 130.0;
const VIDEO_STEP: f32 = 420.0;
/// From the file of a take to its offset, on the right.
const OFFSET_STEP: f32 = 330.0;

fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    path.extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            let mut known = extensions.iter();
            known.any(|known| known.eq_ignore_ascii_case(extension))
        })
}

/// The node that reads this file. None if it is neither sound nor video.
fn kind(path: &Path) -> Option<NodeKind> {
    // The projects hold text.
    let text = path.to_str()?.to_owned();
    if !path.is_file() {
        None
    } else if has_extension(path, VIDEO_EXTENSIONS) {
        Some(NodeKind::Video {
            path: text,
            start: 0.0,
            end: None,
        })
    } else if has_extension(path, MEDIA_EXTENSIONS) {
        Some(NodeKind::File { path: text })
    } else {
        None
    }
}

/// Adds a node per file, one below the other from `position`. Returns the files
/// that cannot be used.
pub fn add(snarl: &mut Snarl<EditorNode>, paths: Vec<PathBuf>, position: Pos2) -> Vec<PathBuf> {
    let mut refused = Vec::new();
    let mut place = position;
    for path in paths {
        let Some(kind) = kind(&path) else {
            refused.push(path);
            continue;
        };
        let video = matches!(kind, NodeKind::Video { .. });
        snarl.insert_node(place, kind.into());
        place += vec2(0.0, if video { VIDEO_STEP } else { AUDIO_STEP });
    }
    refused
}

/// Adds a take recorded over the project, wired to an offset that puts it `at` its
/// place, in seconds.
pub fn add_take(snarl: &mut Snarl<EditorNode>, path: &Path, at: f64, position: Pos2) {
    let Some(kind) = kind(path) else {
        return;
    };
    let position = position.round();
    let file = snarl.insert_node(position, kind.into());
    // Exact to a hundredth of a millisecond, and short to read.
    let before = (at * 1e5).round() / 1e5;
    let offset = NodeKind::Offset { before, after: 0.0 };
    let offset = snarl.insert_node(position + vec2(OFFSET_STEP, 0.0), offset.into());
    snarl.connect(
        OutPinId {
            node: file,
            output: 0,
        },
        InPinId {
            node: offset,
            input: 0,
        },
    );
}

/// The files that a pasted text names, one per line, as whole paths or `file:`
/// addresses. None at all if any line is something else.
pub fn named(text: &str) -> Vec<PathBuf> {
    let lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let paths: Option<Vec<_>> = lines
        .map(|line| match line.strip_prefix("file://") {
            Some(encoded) => decode(encoded),
            None => Some(PathBuf::from(line)).filter(|path| path.is_absolute() && path.is_file()),
        })
        .collect();
    paths.unwrap_or_default()
}

/// Replaces the `%20` and the like of an address.
fn decode(address: &str) -> Option<PathBuf> {
    let mut bytes = Vec::with_capacity(address.len());
    let mut rest = address.as_bytes();
    while let Some((&byte, after)) = rest.split_first() {
        if byte == b'%' {
            let digits = std::str::from_utf8(after.get(..2)?).ok()?;
            bytes.push(u8::from_str_radix(digits, 16).ok()?);
            rest = &after[2..];
        } else {
            bytes.push(byte);
            rest = after;
        }
    }
    String::from_utf8(bytes).ok().map(PathBuf::from)
}

/// The files copied in a file manager.
#[cfg(not(test))]
pub fn copied() -> Vec<PathBuf> {
    // Not text: the editor knows nothing of it.
    arboard::Clipboard::new()
        .and_then(|mut clipboard| clipboard.get().file_list())
        .unwrap_or_default()
}

#[cfg(test)]
thread_local! {
    /// Stands for the clipboard of the desktop.
    pub static COPIED: std::cell::RefCell<Vec<PathBuf>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
pub fn copied() -> Vec<PathBuf> {
    COPIED.with_borrow(Clone::clone)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_decoded() {
        let text = "file:///tmp/voix%20d%C3%A9but.wav\r\nfile:///tmp/b.mp4\n";
        assert_eq!(
            named(text),
            [Path::new("/tmp/voix début.wav"), Path::new("/tmp/b.mp4")]
        );
        for other in ["", "hello", "file:///tmp/a%2", "/no/such/file.wav", "a.wav"] {
            assert!(named(other).is_empty(), "{other}");
        }
    }
}
