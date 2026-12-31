//! Passes several files through one project.

use std::{
    collections::HashMap,
    f32::consts::TAU,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
};

use ns_core::{AudioBuffer, Connection, Graph, Info, Measure, Node, NodeKind, Plan, Port};
use ns_media::{Batch, Format, MediaError, Settings, export, load_sources, replaceable, run_batch};

const RATE: u32 = 48_000;

struct Directory(PathBuf);

impl Directory {
    fn new(name: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("nodesound-{}-batch-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(path.join("out")).unwrap();
        Self(path)
    }

    /// A tone, a second long.
    fn tone(&self, name: &str, hertz: f32) -> PathBuf {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let tone = (0..RATE).map(|i| 0.3 * (TAU * hertz * i as f32 / RATE as f32).sin());
        let clip = AudioBuffer {
            sample_rate: RATE,
            channels: vec![tone.collect()],
        };
        let graph = graph(&[file(""), NodeKind::Output], &[(0, 1, 0)]);
        let mut plan = Plan::new(&graph, &HashMap::from([(0, Arc::new(clip))]), RATE).unwrap();
        let settings = Settings::new(Format::Wav);
        export(
            &mut plan,
            RATE,
            settings,
            &Info::default(),
            &path,
            &mut |_| true,
        )
        .unwrap();
        path
    }

    fn out(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(self.0.join("out"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Directory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn file(path: &str) -> NodeKind {
    NodeKind::File {
        path: path.to_owned(),
    }
}

fn graph(kinds: &[NodeKind], wires: &[(u32, u32, usize)]) -> Graph {
    Graph {
        nodes: (0..)
            .zip(kinds)
            .map(|(id, kind)| Node {
                id,
                kind: kind.clone(),
                pos: [0.0; 2],
                disabled: false,
            })
            .collect(),
        connections: wires
            .iter()
            .map(|&(from, to, port)| Connection {
                from: Port {
                    node: from,
                    port: 0,
                },
                to: Port { node: to, port },
            })
            .collect(),
        ..Graph::default()
    }
}

/// A voice read twice, once normalized, and music that is normalized too.
fn project(voice: &str, music: &Path) -> Graph {
    let normalize = NodeKind::Normalize {
        measure: Measure::Peak,
        peak: -12.0,
        lufs: -16.0,
        ceiling: Some(-1.0),
    };
    graph(
        &[
            file(voice),
            normalize.clone(),
            file(music.to_str().unwrap()),
            normalize,
            NodeKind::Mixer { inputs: 3 },
            NodeKind::Output,
            file(voice),
            // Not heard.
            file("other.wav"),
        ],
        &[
            (0, 1, 0),
            (1, 4, 0),
            (2, 3, 0),
            (3, 4, 1),
            (6, 4, 2),
            (4, 5, 0),
        ],
    )
}

#[test]
fn every_file_goes_through_the_project() {
    let directory = Directory::new("all");
    let music = directory.tone("music.wav", 220.0);
    let sources = [
        directory.tone("one.wav", 440.0),
        directory.0.join("bad.wav"),
        directory.tone("two.wav", 880.0),
        // The same name in another folder.
        directory.tone("more/one.wav", 660.0),
    ];
    fs::write(&sources[1], "not a sound").unwrap();
    fs::write(directory.0.join("out/two.wav"), "precious").unwrap();
    let mut graph = project("gone.wav", &music);
    assert_eq!(replaceable(&graph), ["gone.wav", music.to_str().unwrap()]);
    graph.info.add_chapter(0.0, "Only of the project".into());

    let batch = Batch {
        graph,
        replaced: "gone.wav".into(),
        files: sources.to_vec(),
        folder: directory.0.join("out"),
        settings: Settings::new(Format::Wav),
    };
    let mut steps = Vec::new();
    let outcomes = run_batch(&batch, RATE, &mut |over, done| {
        steps.push(over as f32 + done);
        true
    });
    assert!(steps.is_sorted(), "{steps:?}");
    let files: Vec<_> = outcomes.iter().map(|outcome| &outcome.file).collect();
    assert_eq!(files, sources.iter().collect::<Vec<_>>());
    let error = outcomes[1].result.as_ref().unwrap_err();
    assert!(error.place.is(&sources[1]));
    assert_eq!(
        directory.out(),
        ["one 2.wav", "one.wav", "two 2.wav", "two.wav"]
    );
    let read = |name: &str| fs::read(directory.0.join("out").join(name)).unwrap();
    assert_eq!(read("two.wav"), b"precious");

    // Each one is what a normal export gives.
    for (source, name) in [(0, "one.wav"), (2, "two 2.wav"), (3, "one 2.wav")] {
        let graph = project(sources[source].to_str().unwrap(), &music);
        let clips = load_sources(&graph, RATE).unwrap().clips;
        let mut plan = Plan::audio(&graph, &clips, RATE).unwrap();
        let path = directory.0.join("alone.wav");
        let settings = Settings::new(Format::Wav);
        export(
            &mut plan,
            RATE,
            settings,
            &Info::default(),
            &path,
            &mut |_| true,
        )
        .unwrap();
        assert!(fs::read(&path).unwrap() == read(name), "{name}");
        let (written, _) = outcomes[source].result.as_ref().unwrap();
        assert_eq!(written.file_name().unwrap(), name);
    }
}

#[test]
fn stopping_keeps_only_finished_files() {
    let directory = Directory::new("stop");
    let source = directory.tone("one.wav", 440.0);
    let batch = Batch {
        graph: graph(&[file("a"), NodeKind::Output], &[(0, 1, 0)]),
        replaced: "a".into(),
        files: vec![source.clone(), source.clone(), source],
        folder: directory.0.join("out"),
        settings: Settings::new(Format::Flac),
    };
    let outcomes = run_batch(&batch, RATE, &mut |over, done| over == 0 || done < 0.5);
    assert_eq!(outcomes.len(), 1);
    assert_eq!(directory.out(), ["one.flac"]);
}

#[test]
fn a_missing_file_of_the_project_is_named() {
    let directory = Directory::new("missing");
    let batch = Batch {
        graph: project("a", Path::new("/nowhere/music.wav")),
        replaced: "a".into(),
        files: vec![directory.tone("one.wav", 440.0)],
        folder: directory.0.join("out"),
        settings: Settings::new(Format::Flac),
    };
    let outcomes = run_batch(&batch, RATE, &mut |_, _| true);
    let error = outcomes[0].result.as_ref().unwrap_err();
    assert!(error.place.is(Path::new("/nowhere/music.wav")));
    assert!(matches!(&error.error, MediaError::Ffmpeg(_)) && error.error.is_missing());
    assert!(directory.out().is_empty());
}

#[test]
fn damaged_files_are_told_with_what_they_were_used_for() {
    let directory = Directory::new("damaged");
    let cut = |name: &str| {
        let path = directory.tone(name, 440.0);
        let whole = fs::read(&path).unwrap();
        fs::write(&path, &whole[..whole.len() / 2]).unwrap();
        path
    };
    let (music, bad) = (cut("music.wav"), cut("bad.wav"));
    let batch = Batch {
        graph: project("a", &music),
        replaced: "a".into(),
        files: vec![
            directory.tone("one.wav", 440.0),
            bad.clone(),
            directory.tone("two.wav", 440.0),
        ],
        folder: directory.0.join("out"),
        settings: Settings::new(Format::Flac),
    };
    let outcomes = run_batch(&batch, RATE, &mut |_, _| true);
    let told = |index: usize| {
        let mut paths: Vec<_> = outcomes[index].damaged.iter().map(|d| &d.path).collect();
        paths.sort();
        paths
    };
    let (music, bad) = (music.to_str().unwrap(), bad.to_str().unwrap());
    assert_eq!(told(0), [music]);
    assert_eq!(told(1), [bad, music]);
    assert_eq!(told(2), [music]);
}
