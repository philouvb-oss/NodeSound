//! Reads videos produced by the `ffmpeg` command line tool.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use ns_media::{MediaError, Picture, Reader, load_video};

const RATE: u32 = 48_000;

/// A directory removed at the end of the test.
struct Directory(PathBuf);

impl Directory {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("nodesound-{}-{name}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn generate(&self, name: &str, arguments: &[&str]) -> PathBuf {
        let path = self.0.join(name);
        let status = Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-y"])
            .args(arguments)
            .arg(&path)
            .status()
            .expect("the ffmpeg command is needed to run the tests");
        assert!(status.success(), "ffmpeg could not create {name}");
        path
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Red for one second, then blue, then green, with few key pictures.
const COLOURS: &str = "color=red:s=64x32:r=10:d=1[a];color=blue:s=64x32:r=10:d=1[b];\
                       color=lime:s=64x32:r=10:d=1[c];[a][b][c]concat=n=3";
const TONE: &str = "sine=frequency=440:sample_rate=44100:duration=3";

/// The colour of one point, as the strongest of red, green and blue.
fn colour(picture: &Picture, x: usize, y: usize) -> char {
    let start = (y * picture.width + x) * 3;
    let [r, g, b] = [0, 1, 2].map(|i| picture.rgb[start + i]);
    if r > 150 && g < 100 && b < 100 {
        'r'
    } else if g > 150 && r < 100 && b < 100 {
        'g'
    } else if b > 150 && r < 100 && g < 100 {
        'b'
    } else {
        '?'
    }
}

fn colours_at(path: &Path, times: &[f64]) -> String {
    let mut reader = Reader::open(path).unwrap();
    times
        .iter()
        .map(|&time| colour(&reader.picture(time, 320, 240).unwrap(), 5, 5))
        .collect()
}

#[test]
fn gives_the_picture_of_a_time_in_any_order() {
    let directory = Directory::new("pictures");
    for name in ["colours.mp4", "colours.mkv", "colours.webm"] {
        let path = directory.generate(name, &["-f", "lavfi", "-i", COLOURS, "-g", "50"]);
        // Forwards, backwards, far ahead and past the end.
        let times = [0.0, 0.9, 1.0, 1.9, 2.5, 0.5, 2.9, 1.5, 99.0, 0.0];
        assert_eq!(colours_at(&path, &times), "rrbbgrgbgr", "{name}");
    }
}

#[test]
fn describes_the_video_and_shrinks_pictures() {
    let directory = Directory::new("description");
    let path = directory.generate("colours.mp4", &["-f", "lavfi", "-i", COLOURS]);
    let mut reader = Reader::open(&path).unwrap();
    let info = reader.info();
    assert_eq!((info.width, info.height), (64, 32));
    assert!((info.duration - 3.0).abs() < 0.05, "{}", info.duration);
    assert!((info.frame_rate - 10.0).abs() < 0.01);
    assert!(!info.has_audio);
    let picture = reader.picture(0.0, 32, 32).unwrap();
    assert_eq!((picture.width, picture.height), (32, 16));
    assert_eq!(picture.rgb.len(), 32 * 16 * 3);
}

#[test]
fn turns_pictures_the_way_the_file_asks() {
    let directory = Directory::new("rotation");
    // Red on the left, blue on the right.
    let halves = "color=red:s=32x32:d=1[a];color=blue:s=32x32:d=1[b];[a][b]hstack";
    let flat = directory.generate("flat.mp4", &["-f", "lavfi", "-i", halves]);
    for (degrees, size, first, last) in [
        // Counterclockwise: the left side goes to the bottom.
        ("90", (32, 64), 'b', 'r'),
        ("-90", (32, 64), 'r', 'b'),
        ("180", (64, 32), 'b', 'r'),
    ] {
        let turned = directory.generate(
            &format!("turned{degrees}.mp4"),
            &[
                "-display_rotation",
                degrees,
                "-i",
                flat.to_str().unwrap(),
                "-c",
                "copy",
            ],
        );
        let mut reader = Reader::open(&turned).unwrap();
        assert_eq!(
            (reader.info().width, reader.info().height),
            size,
            "{degrees}"
        );
        let picture = reader.picture(0.0, 320, 240).unwrap();
        let (x, y) = (picture.width - 3, picture.height - 3);
        assert_eq!(colour(&picture, 2, 2), first, "{degrees}");
        assert_eq!(colour(&picture, x, y), last, "{degrees}");
    }
}

#[test]
fn the_sound_lasts_as_long_as_the_pictures() {
    let directory = Directory::new("sound");
    let with = directory.generate(
        "with.mp4",
        &["-f", "lavfi", "-i", COLOURS, "-f", "lavfi", "-i", TONE],
    );
    let clip = load_video(&with, RATE).unwrap();
    assert!(clip.video.as_ref().unwrap().has_audio);
    assert_eq!(clip.audio.frames(), 3 * RATE as usize);
    assert!(clip.audio.channels[0].iter().any(|&s| s.abs() > 0.05));

    let without = directory.generate("without.mp4", &["-f", "lavfi", "-i", COLOURS]);
    let clip = load_video(&without, RATE).unwrap();
    assert!(!clip.video.unwrap().has_audio);
    assert_eq!(clip.audio.frames(), 3 * RATE as usize);
    assert!(clip.audio.channels[0].iter().all(|&s| s == 0.0));
}

#[test]
fn sound_that_starts_late_stays_in_step() {
    let directory = Directory::new("late");
    let path = directory.generate(
        "late.mkv",
        &[
            "-f",
            "lavfi",
            "-i",
            COLOURS,
            "-itsoffset",
            "1",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:sample_rate=48000:duration=1",
            "-c:a",
            "pcm_s16le",
        ],
    );
    let clip = load_video(&path, RATE).unwrap();
    let second = |i: usize| &clip.audio.channels[0][i * RATE as usize..][..RATE as usize];
    let loud = |samples: &[f32]| samples.iter().filter(|s| s.abs() > 0.05).count();
    assert!(loud(second(0)) < 100, "{}", loud(second(0)));
    assert!(loud(second(1)) > 10_000, "{}", loud(second(1)));
    assert!(loud(second(2)) < 100, "{}", loud(second(2)));
}

#[test]
fn refuses_what_has_no_pictures() {
    let directory = Directory::new("nopictures");
    let path = directory.generate("tone.wav", &["-f", "lavfi", "-i", TONE]);
    assert!(matches!(load_video(&path, RATE), Err(MediaError::NoVideo)));
}
