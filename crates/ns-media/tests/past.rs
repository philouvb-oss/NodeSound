//! Projects saved by every past version still open, and still sound the same.
//! Each holds every kind of node its version knew. They were written by the code
//! of these versions: never change them.

use std::{
    path::{Path, PathBuf},
    thread,
};

use ns_core::{AudioBuffer, DEFAULT_SAMPLE_RATE, Plan};

fn projects() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/projects")
}

/// The level of a sound, in dB.
fn level(audio: &AudioBuffer) -> f64 {
    let samples = audio.channels.iter().flatten();
    let count = samples.clone().count().max(1);
    let power: f64 = samples.map(|&s| f64::from(s).powi(2)).sum();
    10.0 * (power / count as f64).log10()
}

#[test]
fn projects_of_past_versions_sound_the_same() {
    // The nodes, the frames and the level. The AppImage of each version gives
    // the same, but for the treble of the equalizer, wrong before 0.9.
    let expected = [
        ("0.1.0", 4, 0, 0.0),
        ("0.2.0", 21, 379_200, -25.23),
        ("0.3.0", 23, 379_200, -25.23),
        ("0.4.0", 23, 379_200, -25.23),
        ("0.5.2", 28, 337_067, -24.70),
        ("0.6.1", 28, 337_067, -24.70),
        ("0.7.2", 33, 482_133, -23.75),
        ("0.8.0", 33, 482_133, -23.75),
        ("0.9.0", 37, 482_133, -23.76),
        ("0.10.0", 37, 482_133, -23.76),
        ("0.11.0", 38, 469_333, -23.81),
        ("1.0.0", 38, 469_333, -23.81),
        ("1.1.0", 38, 469_333, -23.81),
    ];
    // Each in its thread, as some of these effects take long.
    thread::scope(|scope| {
        for expected in expected {
            scope.spawn(move || check(expected));
        }
    });
}

fn check((version, nodes, frames, expected): (&str, usize, u64, f64)) {
    let path = projects().join(format!("{version}.nsound"));
    let graph = ns_core::load(&path).unwrap_or_else(|error| panic!("{version}: {error}"));
    assert_eq!(graph.nodes.len(), nodes, "{version}");
    let clips = ns_media::load_sources(&graph, DEFAULT_SAMPLE_RATE)
        .unwrap()
        .clips;
    let mut plan = Plan::audio(&graph, &clips, DEFAULT_SAMPLE_RATE).unwrap();
    assert_eq!(plan.frames(), frames, "{version}");
    if frames > 0 {
        let audio =
            ns_media::whole(&mut plan, DEFAULT_SAMPLE_RATE, &ns_core::Stop::default()).unwrap();
        let level = level(&audio);
        assert!((level - expected).abs() < 0.05, "{version}: {level}");
    }
    // Saved again, nothing is lost.
    let copy =
        std::env::temp_dir().join(format!("nodesound-{}-{version}.nsound", std::process::id()));
    ns_core::save(&copy, &graph).unwrap();
    assert_eq!(ns_core::load(&copy).unwrap(), graph, "{version}");
    std::fs::remove_file(copy).unwrap();
}

/// A version that is released leaves its project here.
#[test]
fn the_current_version_has_its_project() {
    let mut numbers = env!("CARGO_PKG_VERSION").split('.');
    let minor = format!("{}.{}.", numbers.next().unwrap(), numbers.next().unwrap());
    let found = std::fs::read_dir(projects()).unwrap().any(|entry| {
        entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(&minor)
    });
    assert!(found, "tests/projects has no project of {minor}x");
}
