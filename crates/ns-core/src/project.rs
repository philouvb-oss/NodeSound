//! Reading and writing `.nsound` project files.

use std::{
    fs,
    io::{self, Write},
    path::Path,
};

use serde::{Deserialize, Serialize};

use crate::{Graph, GraphError};

const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
struct ProjectFile {
    version: u32,
    graph: Graph,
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
    graph.validate()?;
    let file = ProjectFile {
        version: VERSION,
        graph: graph.clone(),
    };
    let json = serde_json::to_string_pretty(&file)?;
    // Write next to the target, then rename, so a failure keeps the old file.
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let mut file = fs::File::create(&temporary)?;
    file.write_all(json.as_bytes())?;
    // On the disk before it takes the place of the old one, in case of a power cut.
    file.sync_all()?;
    fs::rename(&temporary, path)?;
    Ok(())
}

pub fn load(path: &Path) -> Result<Graph, ProjectError> {
    let json = fs::read_to_string(path)?;
    let Header { version } = serde_json::from_str(&json)?;
    if version != VERSION {
        return Err(ProjectError::Version(version));
    }
    let file: ProjectFile = serde_json::from_str(&json)?;
    file.graph.validate()?;
    Ok(file.graph)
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
