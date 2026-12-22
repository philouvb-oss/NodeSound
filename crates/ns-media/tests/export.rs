//! Writes files and reads them back.

use std::{collections::HashMap, f32::consts::TAU, fs, path::PathBuf, sync::Arc};

use ns_core::{AudioBuffer, Connection, Graph, Node, NodeKind, Plan, Port};
use ns_media::{Format, MediaError, Settings, export, load};

const RATE: u32 = 48_000;

/// One second of a 440 Hz tone, through a gain node.
fn plan(amplitude: f32, gain: f32) -> Plan {
    let tone = (0..RATE)
        .map(|i| amplitude * (TAU * 440.0 * i as f32 / RATE as f32).sin())
        .collect();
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
    let report = export(&mut plan(0.5, 0.0), RATE, settings, path, &mut |_| true)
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
                        export(&mut plan(0.5, 0.0), RATE, settings, &path, &mut |_| true)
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
        &path,
        &mut |_| true,
    )
    .unwrap();
    assert!(report.clipped > 10_000, "{report:?}");
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn a_cancelled_export_leaves_files_alone() {
    let directory = directory("cancel");
    let path = directory.join("kept.wav");
    fs::write(&path, "previous content").unwrap();
    let settings = Settings::new(Format::Wav);
    let result = export(&mut plan(0.5, 0.0), RATE, settings, &path, &mut |done| {
        done < 0.5
    });
    assert!(matches!(result, Err(MediaError::Cancelled)));
    assert_eq!(fs::read_to_string(&path).unwrap(), "previous content");
    assert_eq!(fs::read_dir(&directory).unwrap().count(), 1);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn rejects_unavailable_settings() {
    let settings = Settings {
        sample_rate: 44_100,
        ..Settings::new(Format::Opus)
    };
    let path = std::env::temp_dir().join("nodesound-never-written.opus");
    let result = export(&mut plan(0.5, 0.0), RATE, settings, &path, &mut |_| true);
    assert!(matches!(result, Err(MediaError::Settings)));
    assert!(Format::from_path("song.xyz".as_ref()).is_err());
    assert_eq!(Format::from_path("A.FLAC".as_ref()).unwrap(), Format::Flac);
}
