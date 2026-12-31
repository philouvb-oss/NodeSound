//! Reading and writing `.nsound` project files.

use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::{Graph, GraphError, replace};

const VERSION: u32 = 1;
/// That of NodeSound.
const PROGRAM: &str = env!("CARGO_PKG_VERSION");

#[derive(Serialize, Deserialize)]
struct ProjectFile {
    version: u32,
    /// The version of NodeSound that wrote the file. None up to 1.1.1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    program: Option<String>,
    graph: Graph,
    /// In a copy of unsaved work, the file of its project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    project: Option<String>,
    /// In the same copy, what that file held when the work on it began.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    stamp: Option<Stamp>,
    /// The files of the nodes, by node id, from the folder of the project: they
    /// are found again if they move together. The graph has their whole paths.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    relative: BTreeMap<u32, String>,
    /// The same for the cover image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    relative_cover: Option<String>,
}

/// The way from `folder` to `file`, both whole paths. None if they have nothing
/// in common, as they would not move together.
fn relative(folder: &Path, file: &Path) -> Option<PathBuf> {
    let common = folder
        .components()
        .zip(file.components())
        .take_while(|(a, b)| a == b)
        .count();
    let shared = file.components().take(common);
    if !shared
        .into_iter()
        .any(|c| matches!(c, Component::Normal(_)))
    {
        return None;
    }
    let up = folder
        .components()
        .skip(common)
        .map(|_| Component::ParentDir);
    Some(up.chain(file.components().skip(common)).collect())
}

/// Follows a path given by [`relative`], leaving no `..` in it.
fn follow(folder: &Path, way: &str) -> PathBuf {
    let mut path = folder.to_owned();
    for component in Path::new(way).components() {
        match component {
            Component::ParentDir => {
                path.pop();
            }
            Component::CurDir => {}
            other => path.push(other),
        }
    }
    path
}

/// The folder of a project, as a whole path.
fn folder(project: &Path) -> Option<PathBuf> {
    Some(std::path::absolute(project).ok()?.parent()?.to_owned())
}

/// The way from `folder` to `file`, as text.
fn relative_text(folder: &Path, file: &str) -> Option<String> {
    Some(relative(folder, Path::new(file))?.to_str()?.to_owned())
}

/// The file found by following `way` from `folder`, if there is one.
fn found(folder: &Path, way: Option<&String>) -> Option<String> {
    let file = follow(folder, way?);
    file.is_file().then(|| file.to_str().map(str::to_owned))?
}

/// Only the versions, so that newer files are reported as such.
#[derive(Deserialize)]
struct Header {
    version: u32,
    #[serde(default)]
    program: Option<String>,
}

/// Whether version `a` of NodeSound comes after `b`. False if one makes no sense.
fn after(a: &str, b: &str) -> bool {
    let numbers = |version: &str| -> Option<Vec<u32>> {
        // Without what tells a trial version, such as `-beta`.
        let version = version.split(['-', '+']).next()?;
        version.split('.').map(|part| part.parse().ok()).collect()
    };
    matches!((numbers(a), numbers(b)), (Some(a), Some(b)) if a > b)
}

/// Whether `again`, which was written from what was understood of `file`, lacks
/// some of its settings.
fn lacks(again: &Value, file: &Value) -> bool {
    match (again, file) {
        (Value::Object(again), Value::Object(file)) => file
            .iter()
            .any(|(key, value)| again.get(key).is_none_or(|again| lacks(again, value))),
        (Value::Array(again), Value::Array(file)) => {
            again.len() < file.len() || again.iter().zip(file).any(|(a, b)| lacks(a, b))
        }
        _ => false,
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ProjectError {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Graph(#[from] GraphError),
    #[error("unsupported project version {0}")]
    Version(u32),
    /// With the version of NodeSound that made it.
    #[error("made by a newer version of NodeSound ({0}), which is needed to open it")]
    Newer(String),
}

/// Tells what a project file holds from anything else it may hold later. Not its
/// date: copying or synchronizing a file may change it alone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp(u64);

impl Stamp {
    /// FNV-1a. It is stored: another version must find the same.
    fn of(content: &[u8]) -> Self {
        Self(content.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
        }))
    }
}

/// The stamp of a project file, as it is now.
pub fn stamp(path: &Path) -> io::Result<Stamp> {
    Ok(Stamp::of(&fs::read(path)?))
}

/// Returns the stamp of what was written.
pub fn save(path: &Path, graph: &Graph) -> Result<Stamp, ProjectError> {
    let folder = folder(path);
    let way = |file: &str| relative_text(folder.as_deref()?, file);
    let files = graph.nodes.iter();
    let file = ProjectFile {
        version: VERSION,
        program: Some(PROGRAM.to_owned()),
        graph: graph.clone(),
        project: None,
        stamp: None,
        relative: files
            .filter_map(|node| Some((node.id, way(node.kind.path()?)?)))
            .collect(),
        relative_cover: way(&graph.info.cover),
    };
    write(path, &file, true)
}

/// Writes a copy of unsaved work to `path`. It remembers the file of the
/// `project`, if it has one and its path is text, and its `stamp` when the work
/// began.
pub fn save_backup(
    path: &Path,
    graph: &Graph,
    project: Option<&Path>,
    stamp: Option<Stamp>,
) -> Result<(), ProjectError> {
    let file = ProjectFile {
        version: VERSION,
        program: Some(PROGRAM.to_owned()),
        graph: graph.clone(),
        project: project.and_then(Path::to_str).map(str::to_owned),
        stamp,
        // It is not where the project is.
        relative: BTreeMap::new(),
        relative_cover: None,
    };
    // Often written by the interface, which is not to wait for the disk.
    write(path, &file, false)?;
    Ok(())
}

/// `flush` makes sure that the file is on the disk before it takes the place of
/// the old one, in case of a power cut.
fn write(path: &Path, file: &ProjectFile, flush: bool) -> Result<Stamp, ProjectError> {
    file.graph.validate()?;
    let json = serde_json::to_string_pretty(file)?;
    replace(path, |_, file| {
        file.write_all(json.as_bytes())?;
        if flush {
            file.sync_all()?;
        }
        Ok(Stamp::of(json.as_bytes()))
    })
}

/// `name`, or `name 2` and so on: the first that `accept` takes.
pub fn numbered<T>(
    stem: &str,
    extension: Option<&str>,
    mut accept: impl FnMut(&str) -> Option<T>,
) -> Option<T> {
    (1..10_000).find_map(|number| {
        let mut name = stem.to_owned();
        if number > 1 {
            name.push_str(&format!(" {number}"));
        }
        if let Some(extension) = extension {
            name.push('.');
            name.push_str(extension);
        }
        accept(&name)
    })
}

/// A project that was read.
pub struct Opened {
    pub graph: Graph,
    /// The newer version of NodeSound that made it, if some of its settings are
    /// unknown to this one. Saving it would lose them.
    pub newer: Option<String>,
}

/// Reads a project, like [`open`], whatever is lost of it.
pub fn load(path: &Path) -> Result<Graph, ProjectError> {
    Ok(open(path)?.graph)
}

/// Reads a project. A file that is where the project expects it from its own
/// folder is preferred to its whole path, which may be that of an older copy.
pub fn open(path: &Path) -> Result<Opened, ProjectError> {
    let (file, newer) = read(path)?;
    let ProjectFile {
        mut graph,
        relative,
        relative_cover,
        ..
    } = file;
    if let Some(folder) = folder(path) {
        for node in &mut graph.nodes {
            if let Some(known) = node.kind.path_mut()
                && let Some(found) = found(&folder, relative.get(&node.id))
            {
                *known = found;
            }
        }
        if let Some(found) = found(&folder, relative_cover.as_ref()) {
            graph.info.cover = found;
        }
    }
    Ok(Opened { graph, newer })
}

/// Reads a copy of unsaved work, with the file of its project and the stamp that
/// it had.
pub fn load_backup(path: &Path) -> Result<(Graph, Option<PathBuf>, Option<Stamp>), ProjectError> {
    let (file, _) = read(path)?;
    Ok((file.graph, file.project.map(PathBuf::from), file.stamp))
}

/// No setting nor position is as far from zero.
const FARTHEST: f64 = 1e6;

/// Brings back the numbers that are too large for a setting, which would become
/// infinite: these cannot be written. Returns whether there were some.
fn bring_back(value: &mut Value) -> bool {
    match value {
        // A stamp is large, but whole.
        Value::Number(number) if number.is_f64() => {
            let far = number.as_f64().filter(|n| n.abs() > FARTHEST);
            if let Some(far) = far {
                *value = Value::from(FARTHEST.copysign(far));
            }
            far.is_some()
        }
        Value::Array(values) => values.iter_mut().fold(false, |all, v| bring_back(v) | all),
        Value::Object(values) => values
            .values_mut()
            .fold(false, |all, v| bring_back(v) | all),
        _ => false,
    }
}

/// Reads JSON without its absurd numbers.
fn parse<T: DeserializeOwned>(json: &str) -> serde_json::Result<T> {
    let mut value = serde_json::from_str(json)?;
    if bring_back(&mut value) {
        serde_json::from_value(value)
    } else {
        // Its errors tell the line.
        serde_json::from_str(json)
    }
}

/// Nodes on their way to another window, as text.
#[derive(Serialize, Deserialize)]
struct Copied {
    /// Also tells this text from any other.
    nodesound_nodes: u32,
    graph: Graph,
}

/// Writes copied nodes as text, for the clipboard.
pub fn to_text(graph: &Graph) -> Result<String, ProjectError> {
    let copied = Copied {
        nodesound_nodes: VERSION,
        graph: graph.clone(),
    };
    Ok(serde_json::to_string(&copied)?)
}

/// Reads copied nodes. None if `text` is something else, or if the nodes cannot
/// be used.
pub fn from_text(text: &str) -> Option<Graph> {
    let mut copied: Copied = parse(text).ok()?;
    copied.graph.limit();
    (copied.nodesound_nodes == VERSION && copied.graph.validate().is_ok()).then_some(copied.graph)
}

/// Reads a file, and tells the newer version that made it if some of its
/// settings are unknown.
fn read(path: &Path) -> Result<(ProjectFile, Option<String>), ProjectError> {
    let json = fs::read_to_string(path)?;
    let Header { version, program } = serde_json::from_str(&json)?;
    let newer = program.filter(|program| after(program, PROGRAM));
    let understand = || {
        if version != VERSION {
            return Err(ProjectError::Version(version));
        }
        let file: ProjectFile = parse(&json)?;
        file.graph.validate()?;
        Ok(file)
    };
    let Some(newer) = newer else {
        let mut file = understand()?;
        file.graph.limit();
        return Ok((file, None));
    };
    // Whatever is wrong, it is right for that version.
    let Ok(mut file) = understand() else {
        return Err(ProjectError::Newer(newer));
    };
    let lost = lacks(&serde_json::to_value(&file)?, &serde_json::from_str(&json)?);
    file.graph.limit();
    Ok((file, lost.then_some(newer)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Node, NodeKind,
        graph::{MAX_CROSSFADE, MAX_LOOP, MAX_LOOPS, MAX_OFFSET},
    };

    fn temporary(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!("nodesound-{}-{name}", std::process::id()))
    }

    #[test]
    fn round_trip() {
        let graph = Graph {
            nodes: vec![Node {
                id: 4,
                kind: NodeKind::Gain {
                    db: -6.0,
                    depth: 1.0,
                },
                pos: [10.0, 20.0],
                disabled: false,
            }],
            connections: vec![],
            ..Graph::default()
        };
        let path = temporary("round-trip.nsound");
        save(&path, &graph).unwrap();
        assert_eq!(load(&path).unwrap(), graph);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn extreme_settings_are_brought_back() {
        let nodes = r#"
            {"id": 0, "kind": {"type": "offset", "before": 1e30, "after": -5}, "pos": [1e39, 0]},
            {"id": 1, "kind": {"type": "loop", "length": "times", "times": 4000000000,
                "seconds": 1e300, "crossfade": 1e9}, "pos": [0, 0]},
            {"id": 2, "kind": {"type": "gain", "db": 1e39}, "pos": [0, 0]},
            {"id": 3, "kind": {"type": "offset", "before": 3600, "after": 0.25}, "pos": [0, 0]}"#;
        let graph = format!(r#"{{"nodes": [{nodes}], "connections": []}}"#);
        let path = temporary("extreme.nsound");
        fs::write(&path, format!(r#"{{"version": 1, "graph": {graph}}}"#)).unwrap();
        let opened = load(&path).unwrap();
        let offset = |before, after| NodeKind::Offset { before, after };
        assert_eq!(opened.nodes[0].kind, offset(MAX_OFFSET, 0.0));
        assert!(opened.nodes[0].pos[0].is_finite());
        let NodeKind::Loop {
            times,
            seconds,
            crossfade,
            ..
        } = opened.nodes[1].kind
        else {
            panic!("another kind");
        };
        assert_eq!(
            (times, seconds, crossfade),
            (MAX_LOOPS, MAX_LOOP, MAX_CROSSFADE)
        );
        // What the interface allows is kept.
        assert_eq!(opened.nodes[3].kind, offset(3_600.0, 0.25));
        // The same for a copy of the work and for pasted nodes.
        assert_eq!(load_backup(&path).unwrap().0, opened);
        let text = format!(r#"{{"nodesound_nodes": 1, "graph": {graph}}}"#);
        assert_eq!(from_text(&text).unwrap(), opened);
        // An infinite number would be written as nothing, and not be read again.
        save(&path, &opened).unwrap();
        assert_eq!(load(&path).unwrap(), opened);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn stamps_tell_contents_apart() {
        // Never to change: they are stored.
        assert_eq!(Stamp::of(b"a"), Stamp(0xaf63_dc4c_8601_ec8c));
        let path = temporary("stamp.nsound");
        assert!(stamp(&path).is_err());
        let first = save(&path, &Graph::default()).unwrap();
        assert_eq!(stamp(&path).unwrap(), first);
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, text + " ").unwrap();
        assert_ne!(stamp(&path).unwrap(), first);
        // A copy of the work remembers it.
        let project = Some(Path::new("/x/a.nsound"));
        save_backup(&path, &Graph::default(), project, Some(first)).unwrap();
        let (_, file, found) = load_backup(&path).unwrap();
        assert_eq!((file.as_deref(), found), (project, Some(first)));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn keeps_disabled_nodes_and_reads_files_without_them() {
        let node = r#"{"id": 0, "kind": {"type": "output"}, "pos": [0, 0]}"#;
        let mut node: Node = serde_json::from_str(node).unwrap();
        assert!(!node.disabled);
        assert!(!serde_json::to_string(&node).unwrap().contains("disabled"));
        node.disabled = true;
        let graph = Graph {
            nodes: vec![node],
            connections: vec![],
            ..Graph::default()
        };
        let path = temporary("disabled.nsound");
        save(&path, &graph).unwrap();
        assert_eq!(load(&path).unwrap(), graph);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn finds_the_way_between_paths() {
        for (folder, file, way) in [
            ("/p/show", "/p/show/a.wav", Some("a.wav")),
            ("/p/show", "/p/show/media/a.wav", Some("media/a.wav")),
            ("/p/show/x", "/p/media/a.wav", Some("../../media/a.wav")),
            ("/p/show", "/p/showing/a.wav", Some("../showing/a.wav")),
            ("/p", "/q/a.wav", None),
            ("/p", "a.wav", None),
            ("/p", "", None),
        ] {
            let found = relative(Path::new(folder), Path::new(file));
            assert_eq!(found.as_deref(), way.map(Path::new), "{folder} {file}");
            if let Some(way) = way {
                assert_eq!(follow(Path::new(folder), way), Path::new(file));
            }
        }
    }

    #[test]
    fn the_cover_moves_with_the_project() {
        let root = temporary("cover");
        let _ = fs::remove_dir_all(&root);
        let (old, new) = (root.join("old"), root.join("new"));
        fs::create_dir_all(&old).unwrap();
        fs::write(old.join("cover.png"), "").unwrap();
        let mut graph = Graph::default();
        graph.info.cover = old.join("cover.png").to_str().unwrap().to_owned();
        assert_eq!(graph.paths().collect::<Vec<_>>(), [&graph.info.cover]);
        save(&old.join("p.nsound"), &graph).unwrap();
        assert_eq!(load(&old.join("p.nsound")).unwrap(), graph);
        fs::rename(&old, &new).unwrap();
        let moved = load(&new.join("p.nsound")).unwrap();
        assert_eq!(Path::new(&moved.info.cover), new.join("cover.png"));
        // Not found: it stays known where it was.
        fs::remove_file(new.join("cover.png")).unwrap();
        assert_eq!(load(&new.join("p.nsound")).unwrap(), graph);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn files_move_with_their_project() {
        let root = temporary("moving");
        let _ = fs::remove_dir_all(&root);
        let (old, new) = (root.join("old"), root.join("new"));
        fs::create_dir_all(old.join("show")).unwrap();
        let elsewhere = root.join("elsewhere");
        fs::create_dir(&elsewhere).unwrap();
        for file in ["show/a.wav", "b.mp4"] {
            fs::write(old.join(file), "").unwrap();
        }
        let text = |path: &Path| path.to_str().unwrap().to_owned();
        let graph = |folder: &Path| Graph {
            nodes: [
                NodeKind::File {
                    path: text(&folder.join("show/a.wav")),
                },
                NodeKind::Video {
                    path: text(&folder.join("b.mp4")),
                    start: 1.0,
                    end: None,
                },
                NodeKind::File {
                    path: String::new(),
                },
                NodeKind::File {
                    path: text(&folder.join("missing.wav")),
                },
            ]
            .into_iter()
            .zip(0..)
            .map(|(kind, id)| Node {
                id,
                kind,
                pos: [0.0, 0.0],
                disabled: false,
            })
            .collect(),
            connections: vec![],
            ..Graph::default()
        };
        let project = old.join("show/p.nsound");
        save(&project, &graph(&old)).unwrap();
        assert_eq!(load(&project).unwrap(), graph(&old));

        // The project alone: the files are where they were.
        let alone = elsewhere.join("p.nsound");
        fs::copy(&project, &alone).unwrap();
        assert_eq!(load(&alone).unwrap(), graph(&old));

        // All together. What is missing keeps the path that was known.
        fs::rename(&old, &new).unwrap();
        let mut moved = graph(&new);
        moved.nodes[3] = graph(&old).nodes[3].clone();
        assert_eq!(load(&new.join("show/p.nsound")).unwrap(), moved);

        // A copy uses its own files, not those of the original.
        fs::create_dir_all(old.join("show")).unwrap();
        for file in ["show/a.wav", "b.mp4", "show/p.nsound"] {
            fs::copy(new.join(file), old.join(file)).unwrap();
        }
        assert_eq!(load(&new.join("show/p.nsound")).unwrap(), moved);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_newer_versions() {
        let path = temporary("newer.nsound");
        fs::write(&path, r#"{"version": 2, "something": []}"#).unwrap();
        assert!(matches!(load(&path), Err(ProjectError::Version(2))));
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn compares_versions() {
        for (a, b, later) in [
            ("1.2.0", "1.1.9", true),
            ("1.10.0", "1.9.0", true),
            ("2.0.0-beta", "1.9.0", true),
            ("1.1.1", "1.1.1", false),
            ("1.1.0", "1.1.1", false),
            ("next", "1.1.1", false),
        ] {
            assert_eq!(after(a, b), later, "{a} {b}");
        }
    }

    #[test]
    fn tells_what_a_newer_version_made() {
        let path = temporary("program.nsound");
        let project = |program: &str, node: &str| {
            let text = format!(
                r#"{{"version": 1, {program} "graph": {{"connections": [], "nodes": [
                {{"id": 0, "kind": {{{node}}}, "pos": [0, 0]}}]}}}}"#
            );
            fs::write(&path, text).unwrap();
            open(&path).map(|opened| opened.newer)
        };
        let newer = r#""program": "99.0.0","#;
        let gain = r#""type": "gain", "db": 1.0"#;
        let changed = r#""type": "gain", "db": 1.0, "colour": 3"#;
        let unknown = r#""type": "future_node""#;
        assert_eq!(project(newer, gain).unwrap(), None);
        assert_eq!(project(newer, changed).unwrap().as_deref(), Some("99.0.0"));
        let error = project(newer, unknown);
        assert!(matches!(error, Err(ProjectError::Newer(by)) if by == "99.0.0"));
        // Changed by hand: no other version would do better.
        for program in ["", r#""program": "0.1.0","#] {
            assert_eq!(project(program, changed).unwrap(), None);
            assert!(matches!(
                project(program, unknown),
                Err(ProjectError::Json(_))
            ));
        }
        // Even if the format itself changes.
        fs::write(&path, r#"{"version": 2, "program": "99.0.0"}"#).unwrap();
        assert!(matches!(open(&path), Err(ProjectError::Newer(_))));
        // Once saved here, it is like any other.
        save(&path, &Graph::default()).unwrap();
        assert!(fs::read_to_string(&path).unwrap().contains(PROGRAM));
        assert_eq!(open(&path).unwrap().newer, None);
        fs::remove_file(path).unwrap();
    }
}
