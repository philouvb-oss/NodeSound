//! Decodes files produced by the `ffmpeg` command line tool.

use std::{fs, path::PathBuf, process::Command, thread, time::Instant};

use ns_core::Stop;
use ns_media::{MediaError, load, load_until};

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

/// One second of a 440 Hz tone.
const TONE: [&str; 4] = [
    "-f",
    "lavfi",
    "-i",
    "sine=frequency=440:sample_rate=44100:duration=1",
];

fn frequency(samples: &[f32]) -> f64 {
    let rising = samples
        .windows(2)
        .filter(|pair| pair[0] < 0.0 && pair[1] >= 0.0)
        .count();
    rising as f64 * f64::from(RATE) / samples.len() as f64
}

#[test]
fn reads_common_formats() {
    let directory = Directory::new("formats");
    let formats = [
        "tone.wav",
        "tone.flac",
        "tone.mp3",
        "tone.ogg",
        "tone.opus",
        "tone.m4a",
        "tone.aiff",
        "tone.wma",
        "tone.wv",
        // A name FFmpeg would read as a URL without the `file:` prefix.
        "take:2.wav",
    ];
    for name in formats {
        let clip = load(&directory.generate(name, &TONE), RATE)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(clip.audio.channels.len(), 1, "{name}");
        assert_eq!(clip.audio.sample_rate, RATE, "{name}");
        let seconds = clip.audio.seconds();
        assert!((seconds - 1.0).abs() < 0.1, "{name}: {seconds} s");
        let hertz = frequency(&clip.audio.channels[0]);
        assert!((hertz - 440.0).abs() < 25.0, "{name}: {hertz} Hz");
    }
}

#[test]
fn reads_the_audio_of_a_video() {
    let directory = Directory::new("video");
    let mut arguments = TONE.to_vec();
    arguments.extend(["-f", "lavfi", "-i", "color=size=64x64:duration=1"]);
    let path = directory.generate("clip.mkv", &arguments);
    let clip = load(&path, RATE).unwrap();
    assert!((clip.audio.seconds() - 1.0).abs() < 0.1);
    assert_eq!(clip.source.sample_rate, 44_100);
}

/// A 16-bit WAV does not name its channels.
#[test]
fn keeps_both_sides_of_a_plain_stereo_file() {
    let directory = Directory::new("stereo");
    let path = directory.generate(
        "stereo.wav",
        &[
            "-f",
            "lavfi",
            "-i",
            "aevalsrc=0.5*sin(2*PI*440*t)|0:s=44100:d=1",
        ],
    );
    let clip = load(&path, RATE).unwrap();
    assert_eq!(clip.source.channels, 2);
    let [left, right] = &clip.audio.channels[..] else {
        panic!("{} channels", clip.audio.channels.len());
    };
    let peak = |samples: &[f32]| samples.iter().fold(0.0f32, |peak, s| peak.max(s.abs()));
    assert!(peak(left) > 0.4, "left {}", peak(left));
    assert!(peak(right) < 0.01, "right {}", peak(right));
}

#[test]
fn downmixes_surround_to_stereo() {
    let directory = Directory::new("surround");
    let mut arguments = TONE.to_vec();
    arguments.extend(["-ac", "6"]);
    let clip = load(&directory.generate("surround.wav", &arguments), RATE).unwrap();
    assert_eq!(clip.source.channels, 6);
    assert_eq!(clip.audio.channels.len(), 2);
    assert_eq!(clip.audio.channels[0].len(), clip.audio.channels[1].len());
}

#[test]
fn reports_unusable_files() {
    let directory = Directory::new("errors");
    let video = directory.generate(
        "silent.mkv",
        &["-f", "lavfi", "-i", "color=size=64x64:duration=1"],
    );
    assert!(matches!(load(&video, RATE), Err(MediaError::NoAudio)));

    let garbage = directory.0.join("garbage.wav");
    fs::write(&garbage, b"not audio at all").unwrap();
    assert!(load(&garbage, RATE).is_err());

    assert!(load(&directory.0.join("missing.wav"), RATE).is_err());
}

#[test]
fn whole_files_get_no_silence() {
    let directory = Directory::new("whole");
    // Their decoders give the first pieces late.
    for (name, rate) in [("a.wma", "44100"), ("a.mp3", "8000"), ("a.opus", "48000")] {
        let path = directory.generate(name, &[&TONE[..], &["-ar", rate]].concat());
        let clip = load(&path, RATE).unwrap();
        let sound = &clip.audio.channels[0];
        let sound = &sound[960..sound.len() - 9_600];
        // Longer than a turn of the wave.
        for part in sound.as_chunks::<480>().0 {
            assert!(part.iter().any(|s| s.abs() > 0.01), "{name}");
        }
    }
}

/// Noise, whose size does not depend on what it is made of.
const NOISE: [&str; 4] = ["-f", "lavfi", "-i", "anoisesrc=d=10:a=0.3:r=48000"];

#[test]
fn damaged_files_are_told_apart_from_whole_ones() {
    let directory = Directory::new("damaged");
    let names = ["a.wav", "a.flac", "a.mp3", "a.m4a", "a.mka", "a.ogg"];
    for name in names {
        let path = directory.generate(name, &NOISE);
        assert_eq!(load(&path, RATE).unwrap().damage, None, "{name}");
        let whole = fs::read(&path).unwrap();

        // The start of an MP4 file is of no use without its end, and nothing
        // tells how long an Ogg file was.
        if !["a.m4a", "a.ogg"].contains(&name) {
            fs::write(&path, &whole[..whole.len() / 2]).unwrap();
            let damage = load(&path, RATE).unwrap().damage.expect(name);
            let seconds = damage.seconds.expect(name);
            assert!((seconds - 5.0).abs() < 1.0, "{name}: {seconds}");
        }

        // Nothing tells the samples of a WAV file from others.
        if name != "a.wav" {
            let mut holed = whole.clone();
            holed[whole.len() / 2..whole.len() * 7 / 10].fill(0);
            fs::write(&path, holed).unwrap();
            assert!(load(&path, RATE).unwrap().damage.is_some(), "{name}");
        }
    }
}

#[test]
fn parts_of_files_are_not_damaged() {
    let directory = Directory::new("parts");
    let whole = directory.generate("a.mp3", &NOISE);
    let part = ["-ss", "3.3", "-i", whole.to_str().unwrap(), "-c", "copy"];
    let part = directory.generate("part.mp3", &part);
    assert_eq!(load(&part, RATE).unwrap().damage, None);

    // Tags after the sound.
    let mut tagged = fs::read(&whole).unwrap();
    tagged.extend(b"TAG");
    tagged.extend([b'x'; 125]);
    fs::write(&whole, tagged).unwrap();
    assert_eq!(load(&whole, RATE).unwrap().damage, None);

    // The length is not known while a file is sent.
    let sent = Command::new("ffmpeg")
        .args(["-loglevel", "error"])
        .args(NOISE)
        .args(["-f", "wav", "-"])
        .output()
        .unwrap();
    let path = directory.0.join("sent.wav");
    fs::write(&path, sent.stdout).unwrap();
    assert_eq!(load(&path, RATE).unwrap().damage, None);
}

#[test]
fn a_decoding_can_be_given_up() {
    let directory = Directory::new("given-up");
    let long = ["-f", "lavfi", "-i", "sine=duration=600"];
    let path = directory.generate("long.flac", &long);
    let stop = Stop::default();
    let start = Instant::now();
    assert!(load_until(&path, RATE, &stop).is_ok());
    let whole = start.elapsed();
    let asked = stop.clone();
    let work = thread::spawn(move || load_until(&path, RATE, &asked));
    // In the middle of it.
    thread::sleep(whole / 10);
    stop.ask();
    assert!(matches!(work.join().unwrap(), Err(MediaError::Cancelled)));
}
