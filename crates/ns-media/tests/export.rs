//! Writes files and reads them back.

use std::{
    collections::HashMap,
    f32::consts::TAU,
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::PathBuf,
    process::Command,
    sync::Arc,
};

use ns_core::{AudioBuffer, Connection, Graph, Info, Node, NodeKind, Plan, Port};
use ns_media::{Format, MediaError, Settings, cover_preview, export, load};

const RATE: u32 = 48_000;

/// One second of a 440 Hz tone, through a gain node.
fn plan(amplitude: f32, gain: f32) -> Plan {
    let tone = (0..RATE)
        .map(|i| amplitude * (TAU * 440.0 * i as f32 / RATE as f32).sin())
        .collect();
    plan_of(tone, gain)
}

/// This sound, through a gain node.
fn plan_of(tone: Vec<f32>, gain: f32) -> Plan {
    let node = |id, kind| Node {
        id,
        kind,
        pos: [0.0; 2],
        disabled: false,
    };
    let wire = |from, to| Connection {
        from: Port {
            node: from,
            port: 0,
        },
        to: Port { node: to, port: 0 },
    };
    let file = NodeKind::File {
        path: String::new(),
    };
    let graph = Graph {
        nodes: vec![
            node(0, file),
            node(
                1,
                NodeKind::Gain {
                    db: gain,
                    depth: 1.0,
                },
            ),
            node(2, NodeKind::Output),
        ],
        connections: vec![wire(0, 1), wire(1, 2)],
        ..Graph::default()
    };
    let clip = Arc::new(AudioBuffer {
        sample_rate: RATE,
        channels: vec![tone],
    });
    Plan::new(&graph, &HashMap::from([(0, clip)]), RATE).unwrap()
}

fn directory(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("nodesound-{}-{name}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    path
}

fn check(path: &std::path::Path, settings: Settings) {
    let report = export(
        &mut plan(0.5, 0.0),
        RATE,
        settings,
        &Info::default(),
        path,
        &mut |_| true,
    )
    .unwrap_or_else(|error| panic!("{settings:?}: {error}"));
    assert_eq!(report.clipped, 0, "{settings:?}");
    let clip = load(path, RATE).unwrap_or_else(|error| panic!("{settings:?}: {error}"));
    let channels = if settings.mono { 1 } else { 2 };
    assert_eq!(clip.source.channels, channels, "{settings:?}");
    assert_eq!(
        clip.source.sample_rate, settings.sample_rate,
        "{settings:?}"
    );
    let seconds = clip.audio.seconds();
    assert!((seconds - 1.0).abs() < 0.1, "{settings:?}: {seconds} s");
    let samples = &clip.audio.channels[0];
    // Away from the edges, where lossy encoders leave some ripple.
    let middle = &samples[samples.len() / 4..samples.len() * 3 / 4];
    let rising = middle
        .windows(2)
        .filter(|pair| pair[0] < 0.0 && pair[1] >= 0.0)
        .count();
    let hertz = rising as f64 * f64::from(RATE) / middle.len() as f64;
    assert!((hertz - 440.0).abs() < 25.0, "{settings:?}: {hertz} Hz");
    let peak = middle.iter().fold(0.0f32, |peak, s| peak.max(s.abs()));
    assert!((0.3..0.7).contains(&peak), "{settings:?}: peak {peak}");
}

#[test]
fn every_format_reads_back() {
    let directory = directory("export");
    for format in Format::ALL {
        for &sample_rate in format.sample_rates() {
            for mono in [false, true] {
                let settings = Settings {
                    sample_rate,
                    mono,
                    ..Settings::new(format)
                };
                let path = directory.join(format!("tone.{}", format.extension()));
                check(&path, settings);
            }
        }
        if format.lossy() {
            for &sample_rate in format.sample_rates() {
                for mono in [false, true] {
                    for &bitrate in format.bit_rates(mono) {
                        let settings = Settings {
                            sample_rate,
                            bitrate,
                            mono,
                            ..Settings::new(format)
                        };
                        let path = directory.join(format!("tone.{}", format.extension()));
                        export(
                            &mut plan(0.5, 0.0),
                            RATE,
                            settings,
                            &Info::default(),
                            &path,
                            &mut |_| true,
                        )
                        .unwrap_or_else(|error| panic!("{settings:?}: {error}"));
                    }
                }
            }
        }
        for &bits in format.bit_depths() {
            let settings = Settings {
                bits,
                ..Settings::new(format)
            };
            let path = directory.join(format!("tone.{}", format.extension()));
            check(&path, settings);
            let codec = load(&path, RATE).unwrap().source.codec;
            if format != Format::Flac {
                assert!(codec.contains(&bits.to_string()), "{bits} bits: {codec}");
            }
        }
    }
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn counts_clipped_samples() {
    let directory = directory("clipping");
    let path = directory.join("loud.wav");
    let report = export(
        &mut plan(0.5, 24.0),
        RATE,
        Settings::new(Format::Wav),
        &Info::default(),
        &path,
        &mut |_| true,
    )
    .unwrap();
    assert!(report.clipped > 10_000, "{report:?}");
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn peaks_made_by_the_export_are_told() {
    let directory = directory("peaks");
    // As loud as can be without clipping: nothing but full scale, one way or the
    // other, which no other rate nor any compression can keep.
    let mut state = 1u32;
    let mut noise = |level: f32| {
        let mut side = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            if state >> 31 == 0 { level } else { -level }
        };
        plan_of((0..2 * RATE).map(|_| side()).collect(), 0.0)
    };
    let mut try_out = |level, format: Format, rate| {
        let mut settings = Settings::new(format);
        settings.sample_rate = rate;
        let path = directory.join(format!("out.{}", format.extension()));
        let info = Info::default();
        let report = export(&mut noise(level), RATE, settings, &info, &path, &mut |_| {
            true
        });
        let sides = &load(&path, rate).unwrap().audio.channels;
        let samples = sides.iter().flatten();
        let peak = samples.fold(0.0f32, |peak, s| peak.max(s.abs()));
        (report.unwrap(), peak)
    };
    let (report, _) = try_out(0.99, Format::Wav, 48_000);
    assert_eq!((report.clipped, report.overshoot()), (0, None));
    let (report, _) = try_out(0.99, Format::Wav, 44_100);
    assert!(report.clipped > 1_000, "{report:?}");
    for format in [Format::Mp3, Format::Ogg, Format::Opus, Format::M4a] {
        let (report, peak) = try_out(0.99, format, 48_000);
        assert_eq!(report.clipped, 0);
        let excess = report.overshoot().expect("a warning");
        assert!(excess > 1.0, "{format:?}: {excess}");
        // As in the file, once read again.
        let read = 20.0 * peak.log10();
        assert!((excess - read).abs() < 0.1, "{format:?}: {excess}, {read}");
        // With the room asked for.
        let lower = 10f32.powf(-excess.ceil() / 20.0);
        let (report, _) = try_out(0.99 * lower, format, 48_000);
        assert_eq!(report.overshoot(), None, "{format:?}: {report:?}");
    }
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn a_cancelled_export_leaves_files_alone() {
    let directory = directory("cancel");
    let path = directory.join("kept.wav");
    fs::write(&path, "previous content").unwrap();
    let settings = Settings::new(Format::Wav);
    let result = export(
        &mut plan(0.5, 0.0),
        RATE,
        settings,
        &Info::default(),
        &path,
        &mut |done| done < 0.5,
    );
    assert!(matches!(result, Err(MediaError::Cancelled)));
    assert_eq!(fs::read_to_string(&path).unwrap(), "previous content");
    assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn an_export_to_a_link_changes_its_file() {
    let directory = directory("link");
    let (real, link) = (directory.join("real.mp3"), directory.join("link.mp3"));
    fs::write(&real, "previous content").unwrap();
    fs::set_permissions(&real, fs::Permissions::from_mode(0o640)).unwrap();
    symlink("real.mp3", &link).unwrap();
    // The cover is added to the file once written.
    let cover = directory.join("cover.png");
    image(&cover, "64x64");
    let info = Info {
        cover: cover.to_str().unwrap().into(),
        ..Info::default()
    };
    let settings = Settings::new(Format::Mp3);
    let plan = &mut plan(0.5, 0.0);
    export(plan, RATE, settings, &info, &link, &mut |_| true).unwrap();
    assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(
        fs::metadata(&real).unwrap().permissions().mode() & 0o777,
        0o640
    );
    assert!(load(&real, RATE).unwrap().audio.frames() >= RATE as usize);
    assert_eq!(fs::read_dir(&directory).unwrap().count(), 3);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn rejects_unavailable_settings() {
    let settings = Settings {
        sample_rate: 44_100,
        ..Settings::new(Format::Opus)
    };
    let path = std::env::temp_dir().join("nodesound-never-written.opus");
    let result = export(
        &mut plan(0.5, 0.0),
        RATE,
        settings,
        &Info::default(),
        &path,
        &mut |_| true,
    );
    assert!(matches!(result, Err(MediaError::Settings)));
    assert!(Format::from_path("song.xyz".as_ref()).is_err());
    assert_eq!(Format::from_path("A.FLAC".as_ref()).unwrap(), Format::Flac);
}

#[test]
fn information_and_chapters_read_back() {
    let directory = directory("info");
    let mut info = Info {
        title: "Un été".into(),
        artist: "Moi & toi".into(),
        album: "L’émission".into(),
        year: "2026".into(),
        genre: "Podcast".into(),
        comment: "Première ligne\nseconde = ligne".into(),
        ..Info::default()
    };
    // Not in order, and one that starts after the end.
    for (time, title) in [(0.6, "Fin"), (0.0, "Début"), (0.25, "Été"), (4.0, "Trop")] {
        info.add_chapter(time, title.into());
    }
    for format in Format::ALL {
        let path = directory.join(format!("tone.{}", format.extension()));
        let settings = Settings::new(format);
        export(
            &mut plan(0.5, 0.0),
            RATE,
            settings,
            &info,
            &path,
            &mut |_| true,
        )
        .unwrap();
        let output = Command::new("ffprobe")
            .args(["-v", "error", "-show_chapters", "-show_entries"])
            .args(["format_tags:stream_tags", "-of", "flat"])
            .arg(&path)
            .output()
            .expect("the ffprobe command is needed to run the tests");
        let found = String::from_utf8_lossy(&output.stdout);
        for text in ["Un été", "Moi & toi", "L’émission", "2026", "Podcast"] {
            assert!(
                found.contains(&format!("=\"{text}\"")),
                "{format:?}: {found}"
            );
        }
        assert!(found.contains("seconde = ligne"), "{format:?}: {found}");
        let values = |key: &str| -> Vec<&str> {
            found
                .lines()
                .filter(|line| line.starts_with("chapters."))
                .filter_map(|line| line.split_once(key))
                .map(|(_, value)| value.trim_matches('"'))
                .collect()
        };
        if format.keeps_chapters() {
            let titles = ["Début", "Été", "Fin"];
            assert_eq!(values(".tags.title="), titles, "{format:?}: {found}");
            let starts: Vec<f64> = values(".start_time=")
                .iter()
                .map(|time| time.parse().unwrap())
                .collect();
            for (found, wanted) in starts.iter().zip([0.0, 0.25, 0.6]) {
                assert!((found - wanted).abs() < 0.002, "{format:?}: {starts:?}");
            }
        } else {
            assert!(values(".start_time=").is_empty(), "{format:?}: {found}");
        }
        // Still a sound that can be used.
        let clip = load(&path, RATE).unwrap();
        assert!((clip.audio.seconds() - 1.0).abs() < 0.1, "{format:?}");
    }
    fs::remove_dir_all(directory).unwrap();
}

/// Makes an image with FFmpeg.
fn image(path: &std::path::Path, size: &str) {
    let source = format!("mandelbrot=size={size}");
    let status = Command::new("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", &source])
        .args(["-frames:v", "1"])
        .arg(path)
        .status()
        .expect("the ffmpeg command is needed to run the tests");
    assert!(status.success());
}

#[test]
fn covers_leave_everything_else_as_it_was() {
    let directory = directory("cover");
    let mut described = Info {
        title: "Un été".into(),
        ..Info::default()
    };
    described.add_chapter(0.0, "Début".into());
    described.add_chapter(0.5, "Fin".into());
    // What FFmpeg says of a file, but for its image.
    let probe = |path: &PathBuf| {
        let output = Command::new("ffprobe")
            .args(["-v", "error", "-select_streams", "a", "-show_chapters"])
            .args(["-show_entries", "format_tags:stream_tags", "-of", "flat"])
            .arg(path)
            .output()
            .unwrap();
        let text = String::from_utf8(output.stdout).unwrap();
        // AIFF files only name the program that wrote them if they have texts.
        let lines = text.lines().filter(|line| !line.contains(".encoder="));
        lines.map(str::to_owned).collect::<Vec<_>>()
    };
    for (name, size) in [("cover.jpg", "900x900"), ("cover.png", "300x200")] {
        let cover = directory.join(name);
        image(&cover, size);
        for (info, format) in [Info::default(), described.clone()]
            .into_iter()
            .flat_map(|info| Format::ALL.map(|format| (info.clone(), format)))
        {
            let write = |name: &str, info: &Info| {
                let path = directory.join(format!("{name}.{}", format.extension()));
                let (mut plan, settings) = (plan(0.5, 0.0), Settings::new(format));
                export(&mut plan, RATE, settings, info, &path, &mut |_| true).unwrap();
                path
            };
            let without = write("without", &info);
            let with = write(
                "with",
                &Info {
                    cover: cover.to_str().unwrap().into(),
                    ..info.clone()
                },
            );
            assert_eq!(probe(&with), probe(&without), "{format:?}");
            let sound = |path| load(path, RATE).unwrap().audio;
            assert_eq!(sound(&with).channels, sound(&without).channels);
            let found = Command::new("ffmpeg")
                .args(["-v", "error", "-i"])
                .arg(&with)
                .args(["-map", "0:v:0", "-c", "copy", "-f", "image2pipe", "-"])
                .output()
                .unwrap();
            if format.keeps_cover() {
                let same = found.stdout == fs::read(&cover).unwrap();
                assert!(same, "{format:?} {name}");
            } else {
                assert!(found.stdout.is_empty(), "{format:?} {name}");
            }
        }
    }
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn unusable_covers_are_refused_before_writing() {
    let directory = directory("bad-cover");
    let target = directory.join("tone.mp3");
    fs::write(&target, "before").unwrap();
    let text = directory.join("text.jpg");
    fs::write(&text, "not an image").unwrap();
    let heavy = directory.join("heavy.jpg");
    fs::File::create(&heavy).unwrap().set_len(11 << 20).unwrap();
    for cover in [directory.join("missing.png"), text, heavy] {
        let info = Info {
            cover: cover.to_str().unwrap().into(),
            ..Info::default()
        };
        let settings = Settings::new(Format::Mp3);
        let mut started = false;
        let result = export(
            &mut plan(0.5, 0.0),
            RATE,
            settings,
            &info,
            &target,
            &mut |_| {
                started = true;
                true
            },
        );
        assert!(matches!(result, Err(MediaError::Cover { .. })), "{cover:?}");
        assert!(!started);
        assert!(cover_preview(&info.cover, 96).is_err());
    }
    assert_eq!(fs::read_to_string(&target).unwrap(), "before");
    let good = directory.join("good.png");
    image(&good, "400x200");
    let (picture, width, height) = cover_preview(good.to_str().unwrap(), 96).unwrap();
    assert_eq!((width, height), (400, 200));
    assert_eq!((picture.width, picture.height), (96, 48));
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn quiet_sounds_stay_clean_in_16_bits() {
    let directory = directory("dither");
    let step = 1.0 / 32_768.0;
    let written = |plan: &mut Plan, format, bits| {
        let settings = Settings {
            bits,
            ..Settings::new(format)
        };
        let path = directory.join(format!("a.{}", format.extension()));
        export(plan, RATE, settings, &Info::default(), &path, &mut |_| true).unwrap();
        load(&path, RATE).unwrap().audio.channels[0].clone()
    };
    let wave = |i: usize| (TAU * 440.0 * i as f32 / RATE as f32).sin();
    // How much of a tone is left, and of another that only rounding makes.
    let level = |sound: &[f32], times: usize| {
        let sum: f64 = (0..RATE as usize)
            .map(|i| f64::from(sound[i] * wave(i * times)))
            .sum();
        2.0 * sum / f64::from(RATE) / f64::from(step)
    };
    for format in [Format::Wav, Format::Flac, Format::Aiff] {
        // Under half a step, rounding alone would leave silence.
        let faint = written(&mut plan(0.4 * step, 0.0), format, 16);
        assert!((level(&faint, 1) - 0.4).abs() < 0.03, "{format:?}");
        assert!(faint.iter().all(|s| s.abs() <= 2.0 * step));
        // Rounding alone would add a third of a step or so at three times the
        // frequency.
        let quiet = written(&mut plan(0.7 * step, 0.0), format, 16);
        assert!((level(&quiet, 1) - 0.7).abs() < 0.03, "{format:?}");
        assert!(level(&quiet, 3).abs() < 0.03, "{format:?}");
    }

    // What 16 bits hold is written as it is, silence included.
    let exact: Vec<f32> = (0..RATE as usize)
        .map(|i| {
            if i < 1000 {
                0.0
            } else {
                (wave(i) * 9000.0).round() * step
            }
        })
        .collect();
    let again = written(&mut plan_of(exact.clone(), 0.0), Format::Wav, 16);
    assert!(again == exact);
    // More bits need nothing.
    let float = written(&mut plan(0.4 * step, 0.0), Format::Wav, 32);
    assert!((0..1000).all(|i| (float[i] - 0.4 * step * wave(i)).abs() < 1e-3 * step));
    fs::remove_dir_all(directory).unwrap();
}
