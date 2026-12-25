//! Damaged files and hostile projects end in an error or in a sound, never in a
//! crash. Needs the `ffmpeg` command.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, LazyLock},
    thread,
};

use ns_core::{AudioBuffer, DEFAULT_SAMPLE_RATE, Graph, Plan, engine::MAX_BLOCK};
use ns_media::{Cover, MediaError, Reader};
use serde_json::{Value, json};

/// A folder of its own, removed at the end.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("nodesound-{}-{name}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn generate(&self, name: &str, arguments: &[&str]) -> PathBuf {
        let path = self.0.join(name);
        let status = Command::new("ffmpeg")
            .args(["-v", "error", "-y"])
            .args(arguments)
            .arg(&path)
            .status()
            .expect("ffmpeg runs");
        assert!(status.success(), "{name}");
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Numbers that look random, the same each time.
struct Dice(u64);

impl Dice {
    fn below(&mut self, end: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % end as u64) as usize
    }
}

fn finite(audio: &AudioBuffer) -> bool {
    audio.channels.iter().flatten().all(|s| s.is_finite())
}

/// Everything NodeSound does with a file. Returns whether its sound was read.
fn read(path: &Path) -> bool {
    let sound = ns_media::load(path, DEFAULT_SAMPLE_RATE);
    if let Ok(clip) = &sound {
        assert!(finite(&clip.audio), "{}", path.display());
    }
    if let Ok(clip) = ns_media::load_video(path, DEFAULT_SAMPLE_RATE) {
        assert!(finite(&clip.audio), "{}", path.display());
    }
    if let Ok(mut reader) = Reader::open(path) {
        for time in [0.0, 0.7, 1e9, 0.2] {
            let _ = reader.picture(time, 64, 64);
        }
    }
    let _ = Cover::read(path.to_str().unwrap());
    sound.is_ok()
}

#[test]
fn damaged_files_are_read_or_refused() {
    let folder = Folder::new("damaged");
    let tone = ["-f", "lavfi", "-i", "sine=duration=1"];
    let film = ["-f", "lavfi", "-i", "testsrc=duration=1:size=96x64:rate=10"];
    let both = [&film[..], &tone[..], &["-pix_fmt", "yuv420p"]].concat();
    let picture = [&film[..], &["-frames:v", "1"]].concat();
    let mut dice = Dice(0x9E37_79B9_7F4A_7C15);
    for (name, arguments) in [
        ("a.wav", &tone[..]),
        ("a.flac", &tone),
        ("a.mp3", &tone),
        ("a.ogg", &tone),
        ("a.opus", &tone),
        ("a.m4a", &tone),
        ("a.aiff", &tone),
        ("v.mp4", &both),
        ("v.webm", &both),
        ("v.mkv", &both),
        ("i.png", &picture),
        ("i.jpg", &picture),
    ] {
        let whole = fs::read(folder.generate(name, arguments)).unwrap();
        let path = folder.0.join(format!("bad-{name}"));
        let mut readable = 0;
        let mut check = |bytes: &[u8]| {
            fs::write(&path, bytes).unwrap();
            readable += usize::from(read(&path));
        };
        // A copy that was cut short.
        for part in [0, 1, 10, 50, 90, 99] {
            check(&whole[..whole.len() * part / 100]);
        }
        // Wrong bytes anywhere, then in the header, where they do the most.
        for area in [whole.len(), whole.len().min(300)] {
            for _ in 0..12 {
                let mut bytes = whole.clone();
                for _ in 0..1 + dice.below(20) {
                    bytes[dice.below(area)] = dice.below(256) as u8;
                }
                check(&bytes);
            }
        }
        // Something else under this name.
        let noise: Vec<u8> = (0..5000).map(|_| dice.below(256) as u8).collect();
        check(&noise);
        if !name.starts_with('i') && !name.contains(".o") {
            // A few wrong bytes do not make a whole file unusable. Ogg files are
            // made of large pages, left out whole.
            assert!(readable > 2, "{name}: {readable}");
        }
    }
}

#[test]
fn samples_that_are_not_numbers_are_silent() {
    let folder = Folder::new("not-numbers");
    let tone = ["-f", "lavfi", "-i", "sine=duration=1:sample_rate=48000"];
    let path = folder.generate("a.wav", &[&tone[..], &["-c:a", "pcm_f32le"]].concat());
    let mut bytes = fs::read(&path).unwrap();
    let end = bytes.len();
    for (at, wrong) in [
        (400, f32::NAN),
        (800, f32::INFINITY),
        (1200, -f32::INFINITY),
    ] {
        bytes[end - at..end - at + 4].copy_from_slice(&wrong.to_le_bytes());
    }
    fs::write(&path, bytes).unwrap();
    let clip = ns_media::load(&path, DEFAULT_SAMPLE_RATE).unwrap();
    assert!(finite(&clip.audio));
    assert_eq!(clip.audio.frames(), 48_000);
}

/// A project with every kind of node, each fed by the ones before.
fn everything() -> Value {
    let kinds = json!([
        {"type": "file", "path": "a.wav"},
        {"type": "lfo", "wave": "sine", "rate": 2.0},
        {"type": "envelope", "attack": 0.1, "decay": 0.1, "sustain": 0.5, "hold": 0.1, "release": 0.1},
        {"type": "oscillator", "wave": "square", "frequency": 440.0, "level": -6.0, "duration": 1.0, "pitch": 1.0, "depth": 1.0},
        {"type": "noise", "color": "pink", "level": -20.0, "duration": 1.0},
        {"type": "mixer", "inputs": 2},
        {"type": "concat", "inputs": 2, "crossfade": 0.1},
        {"type": "gain", "db": -3.0, "depth": 1.0},
        {"type": "fade", "fade_in": 0.1, "fade_out": 0.1},
        {"type": "trim", "head": 0.1, "tail": 0.1},
        {"type": "offset", "before": 0.1, "after": 0.1},
        {"type": "pan", "pan": 0.2, "depth": 1.0},
        {"type": "invert", "left": true, "right": false},
        {"type": "splitter"},
        {"type": "filter", "mode": "low_pass", "frequency": 1000.0, "q": 0.7, "octaves": 2.0},
        {"type": "equalizer", "low": 3.0, "mid": -3.0, "mid_frequency": 1000.0, "high": 3.0},
        {"type": "gate", "threshold": -45.0, "reduction": 20.0, "attack": 2.0, "hold": 200.0, "release": 150.0},
        {"type": "duck", "threshold": -35.0, "reduction": 15.0, "attack": 100.0, "hold": 500.0, "release": 800.0},
        {"type": "de_esser", "frequency": 6000.0, "threshold": -30.0, "reduction": 6.0},
        {"type": "compressor", "threshold": -20.0, "ratio": 3.0, "attack": 10.0, "release": 150.0, "makeup": 3.0},
        {"type": "limiter", "ceiling": -1.0, "release": 100.0, "true_peak": true},
        {"type": "delay", "time": 0.2, "feedback": 0.3, "mix": 0.3},
        {"type": "reverb", "decay": 1.0, "damping": 0.5, "mix": 0.3},
        {"type": "loop", "length": "times", "times": 2, "seconds": 5.0, "crossfade": 0.1},
        {"type": "pitch", "semitones": 2.0, "cents": 0.0, "formants": false},
        {"type": "speed", "speed": 1.5},
        {"type": "tempo", "tempo": 1.5},
        {"type": "reverse"},
        {"type": "normalize", "measure": "loudness", "peak": -1.0, "lufs": -16.0, "ceiling": -1.0},
        {"type": "denoise", "mode": "print", "strength": 0.9, "reduction": 12.0, "sensitivity": 6.0, "from": 0.0, "to": 0.5},
        {"type": "output"}
    ]);
    let kinds = kinds.as_array().unwrap();
    let nodes: Vec<Value> = (0..)
        .zip(kinds)
        .map(|(id, kind)| json!({"id": id, "kind": kind, "pos": [10.0, 20.0]}))
        .collect();
    let wire = |from: usize, to: usize, port: usize| json!({"from": {"node": from, "port": 0}, "to": {"node": to, "port": port}});
    // Controls, then a chain from the oscillator on.
    let mut wires = vec![wire(1, 3, 0), wire(2, 3, 1), wire(4, 6, 1), wire(0, 17, 1)];
    wires.extend((5..kinds.len()).map(|to| wire(if to == 5 { 3 } else { to - 1 }, to, 0)));
    json!({"version": 1, "graph": {
        "nodes": nodes,
        "connections": wires,
        "info": {"title": "a", "chapters": [{"time": 0.0, "title": "b"}]}
    }})
}

/// The places of the numbers in `value`.
fn numbers(value: &Value, path: &str, found: &mut Vec<String>) {
    match value {
        Value::Number(_) => found.push(path.to_owned()),
        Value::Array(items) => (0..).zip(items).for_each(|(index, item): (usize, _)| {
            numbers(item, &format!("{path}/{index}"), found);
        }),
        Value::Object(fields) => fields.iter().for_each(|(name, item)| {
            numbers(item, &format!("{path}/{name}"), found);
        }),
        _ => {}
    }
}

/// Opens a project and renders some of what the nodes `heard` give. Returns whether it was opened.
fn try_project(text: &str, path: &Path, heard: &[u32]) -> bool {
    fs::write(path, text).unwrap();
    let Ok(graph) = ns_core::load(path) else {
        return false;
    };
    static SOUND: LazyLock<Arc<AudioBuffer>> = LazyLock::new(|| {
        let tone = |step: f32| (0..48_000).map(move |i| (i as f32 * step).sin() * 0.5);
        Arc::new(AudioBuffer {
            sample_rate: DEFAULT_SAMPLE_RATE,
            channels: vec![tone(0.06).collect(), tone(0.04).collect()],
        })
    });
    let clips: HashMap<u32, Arc<AudioBuffer>> = graph
        .nodes
        .iter()
        .filter(|node| node.kind.path().is_some() || node.kind.renders_ahead())
        .map(|node| (node.id, SOUND.clone()))
        .collect();
    let (mut left, mut right) = (vec![0.0; MAX_BLOCK], vec![0.0; MAX_BLOCK]);
    for &node in heard {
        let Ok(mut plan) = Plan::probe(&graph, &clips, DEFAULT_SAMPLE_RATE, node) else {
            continue;
        };
        for position in [0, 1024, plan.frames() / 2, plan.frames()] {
            plan.render(position, &mut left, &mut right);
            assert!(
                left.iter().chain(&right).all(|s| s.is_finite()),
                "node {node} in {text}"
            );
        }
    }
    true
}

#[test]
fn hostile_projects_are_opened_or_refused() {
    let folder = Folder::new("hostile");
    let path = folder.0.join("p.nsound");
    let project = everything();
    let text = project.to_string();
    let all: Vec<u32> = (0..31).collect();
    assert!(
        try_project(&text, &path, &all),
        "{:?}",
        ns_core::load(&path)
    );
    let mut places = Vec::new();
    numbers(&project, "", &mut places);
    let every = &|places: &[String], path: &Path| {
        let mut opened = 0;
        for place in places {
            // The node changed, and the one that hears it. Those rendered ahead hide
            // what is before them.
            let node = place.strip_prefix("/graph/nodes/");
            let node = node.and_then(|place| place.split('/').next()?.parse().ok());
            let heard: Vec<u32> = node.map_or(vec![22, 30], |node: u32| vec![node, node + 1]);
            for wrong in ["-1e30", "1e30", "1e39", "0", "-1", "4294967295", "1e-30"] {
                let mut project = project.clone();
                *project.pointer_mut(place).unwrap() = serde_json::from_str(wrong).unwrap();
                opened += usize::from(try_project(&project.to_string(), path, &heard));
            }
        }
        opened
    };
    let opened: usize = thread::scope(|scope| {
        let parts = places.chunks(places.len().div_ceil(4)).enumerate();
        let parts = parts.map(|(index, places)| {
            let path = folder.0.join(format!("{index}.nsound"));
            scope.spawn(move || every(places, &path))
        });
        let parts: Vec<_> = parts.collect();
        parts.into_iter().map(|part| part.join().unwrap()).sum()
    });
    // A wrong setting does not make a project unusable.
    assert!(
        opened > places.len() * 3,
        "{opened} of {}",
        places.len() * 7
    );
    // Cut short, or with wrong bytes.
    let mut dice = Dice(0x2545_F491_4F6C_DD1D);
    for length in (0..text.len()).step_by(97) {
        assert!(!try_project(&text[..length], &path, &[]));
    }
    for _ in 0..300 {
        let mut bytes = text.clone().into_bytes();
        for _ in 0..1 + dice.below(4) {
            bytes[dice.below(text.len())] = b" 0123456789{}[],:\"-e.ax"[dice.below(23)];
        }
        try_project(std::str::from_utf8(&bytes).unwrap(), &path, &[22, 30]);
    }
    // Not even text.
    fs::write(&path, [0xff, 0xfe, 0x00, 0x9f]).unwrap();
    assert!(ns_core::load(&path).is_err());
}

#[test]
fn a_folder_that_cannot_be_written_leaves_everything_alone() {
    let missing = Path::new("/proc/nodesound/out.wav");
    let error = ns_core::save(missing, &Graph::default());
    assert!(error.is_err());
    let folder = Folder::new("unwritable");
    // A folder where the file should be: the last step fails.
    let taken = folder.0.join("p.nsound");
    fs::create_dir(&taken).unwrap();
    assert!(ns_core::save(&taken, &Graph::default()).is_err());
    let left: Vec<_> = fs::read_dir(&folder.0).unwrap().collect();
    assert_eq!(left.len(), 1, "a temporary file is left");
    // A full disk: the project saved before stays.
    let project = folder.0.join("q.nsound");
    fs::write(&project, "old").unwrap();
    std::os::unix::fs::symlink("/dev/full", folder.0.join("q.nsound.tmp")).unwrap();
    assert!(ns_core::save(&project, &Graph::default()).is_err());
    assert_eq!(fs::read(&project).unwrap(), b"old");
    assert!(matches!(
        ns_media::load(&taken, DEFAULT_SAMPLE_RATE),
        Err(MediaError::Ffmpeg(_))
    ));
}
