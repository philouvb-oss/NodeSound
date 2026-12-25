//! Reading and writing `.nsound` project files.

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{Graph, GraphError};

const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct ProjectFile {
    version: u32,
    graph: Graph,
    /// In a copy of unsaved work, the file of its project.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    project: Option<String>,
}

/// Only the version, so that newer files are reported as such.
#[derive(Deserialize)]
struct Header {
    version: u32,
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
}

pub fn save(path: &Path, graph: &Graph) -> Result<(), ProjectError> {
    write(path, graph, None, true)
}

/// Writes a copy of unsaved work to `path`. It remembers the file of the
/// `project`, if it has one and its path is text.
pub fn save_backup(path: &Path, graph: &Graph, project: Option<&Path>) -> Result<(), ProjectError> {
    // Often written by the interface, which is not to wait for the disk.
    write(path, graph, project, false)
}

/// `flush` makes sure that the file is on the disk before it takes the place of
/// the old one, in case of a power cut.
fn write(
    path: &Path,
    graph: &Graph,
    project: Option<&Path>,
    flush: bool,
) -> Result<(), ProjectError> {
    graph.validate()?;
    let file = ProjectFile {
        version: VERSION,
        graph: graph.clone(),
        project: project.and_then(Path::to_str).map(str::to_owned),
    };
    let json = serde_json::to_string_pretty(&file)?;
    // Write next to the target, then rename, so a failure keeps the old file.
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let mut file = fs::File::create(&temporary)?;
    file.write_all(json.as_bytes())?;
    if flush {
        file.sync_all()?;
    }
    fs::rename(&temporary, path)?;
    Ok(())
}

pub fn load(path: &Path) -> Result<Graph, ProjectError> {
    Ok(read(path)?.graph)
}

/// Reads a copy of unsaved work, and the file of its project.
pub fn load_backup(path: &Path) -> Result<(Graph, Option<PathBuf>), ProjectError> {
    let file = read(path)?;
    Ok((file.graph, file.project.map(PathBuf::from)))
}

fn read(path: &Path) -> Result<ProjectFile, ProjectError> {
    let json = fs::read_to_string(path)?;
    let Header { version } = serde_json::from_str(&json)?;
    if version != VERSION {
        return Err(ProjectError::Version(version));
    }
    let file: ProjectFile = serde_json::from_str(&json)?;
    file.graph.validate()?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Node, NodeKind};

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
        };
        let path = temporary("round-trip.nsound");
        save(&path, &graph).unwrap();
        assert_eq!(load(&path).unwrap(), graph);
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
        };
        let path = temporary("disabled.nsound");
        save(&path, &graph).unwrap();
        assert_eq!(load(&path).unwrap(), graph);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn rejects_newer_versions() {
        let path = temporary("newer.nsound");
        fs::write(&path, r#"{"version": 2, "something": []}"#).unwrap();
        assert!(matches!(load(&path), Err(ProjectError::Version(2))));
        fs::remove_file(path).unwrap();
    }
}
