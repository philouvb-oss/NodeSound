//! Passing several files through the same project, one after the other.

use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

use ns_core::{AudioBuffer, Graph, Info, NodeKind, Plan, numbered};

use crate::{Cover, Damaged, MediaError, Place, Report, Settings, SourceError, export, load_heard};

/// Files to pass through a project.
pub struct Batch {
    /// Without its disabled nodes.
    pub graph: Graph,
    /// The file of the project that each one takes the place of, in every node
    /// that reads it.
    pub replaced: String,
    pub files: Vec<PathBuf>,
    /// Where the results go, under the names of the files.
    pub folder: PathBuf,
    pub settings: Settings,
}

/// What became of a file.
#[derive(Debug)]
pub struct Outcome {
    pub file: PathBuf,
    /// The file written, or why there is none.
    pub result: Result<(PathBuf, Report), SourceError>,
    /// The files it was made from of which some could not be read.
    pub damaged: Vec<Damaged>,
}

/// The files that can be replaced in what `graph` exports, each once. An empty
/// one is that of a node without a file.
pub fn replaceable(graph: &Graph) -> Vec<String> {
    let outputs = graph.nodes.iter().filter(|n| n.kind == NodeKind::Output);
    let heard: HashSet<u32> = outputs
        .flat_map(|output| graph.upstream(output.id).nodes)
        .map(|node| node.id)
        .collect();
    let mut files: Vec<String> = Vec::new();
    for node in graph.nodes.iter().filter(|node| heard.contains(&node.id)) {
        if let NodeKind::File { path } = &node.kind
            && !files.contains(path)
        {
            files.push(path.clone());
        }
    }
    files
}

/// Exports every file of `batch`. One that fails does not stop the others.
/// `progress` receives how many are over and the fraction done of the next one,
/// and returns false to stop: the files that were not finished have no outcome.
pub fn run_batch(
    batch: &Batch,
    sample_rate: u32,
    progress: &mut dyn FnMut(usize, f32) -> bool,
) -> Vec<Outcome> {
    let mut graph = batch.graph.clone();
    let changing: Vec<u32> = graph
        .nodes
        .iter()
        .filter(|node| matches!(&node.kind, NodeKind::File { path } if *path == batch.replaced))
        .map(|node| node.id)
        .collect();
    // What does not depend on the file, kept from one to the next.
    let mut kept: HashMap<u32, Arc<AudioBuffer>> = HashMap::new();
    let mut kept_damaged: Vec<Damaged> = Vec::new();
    let mut outcomes = Vec::new();
    for (index, file) in batch.files.iter().enumerate() {
        if !progress(index, 0.0) {
            break;
        }
        let mut damaged = kept_damaged.clone();
        let result = (|| {
            let failed = |error: MediaError| SourceError {
                place: Place::File(file.display().to_string()),
                error,
            };
            // Before the long work.
            Cover::wanted(batch.settings.format, &graph.info).map_err(failed)?;
            let text = file.to_str().ok_or_else(|| failed(MediaError::Path))?;
            for node in &mut graph.nodes {
                if changing.contains(&node.id)
                    && let Some(path) = node.kind.path_mut()
                {
                    text.clone_into(path);
                }
            }
            let sources = load_heard(&graph, sample_rate, Plan::audio, kept.clone())?;
            let mut clips = sources.clips;
            damaged.extend(sources.damaged);
            kept_damaged = damaged.clone();
            kept_damaged.retain(|known| known.path != text);
            let mut plan =
                Plan::audio(&graph, &clips, sample_rate).map_err(|error| failed(error.into()))?;
            clips.retain(|&id, _| {
                let before = graph.upstream(id).nodes;
                !before.iter().any(|node| changing.contains(&node.id))
            });
            kept = clips;
            write(batch, file, &mut plan, sample_rate, &mut |done| {
                progress(index, done)
            })
            .map_err(failed)
        })();
        if let Err(SourceError {
            error: MediaError::Cancelled,
            ..
        }) = result
        {
            break;
        }
        outcomes.push(Outcome {
            file: file.clone(),
            result,
            damaged,
        });
    }
    outcomes
}

/// What is said of the result for one file: chapters are those of another
/// sound, and so is the title.
fn info_for(info: &Info, stem: &str) -> Info {
    let mut info = Info {
        chapters: Vec::new(),
        ..info.clone()
    };
    if !info.is_empty() {
        stem.clone_into(&mut info.title);
    }
    info
}

/// Exports to a new file, named after `source`.
fn write(
    batch: &Batch,
    source: &Path,
    plan: &mut Plan,
    sample_rate: u32,
    progress: &mut dyn FnMut(f32) -> bool,
) -> Result<(PathBuf, Report), MediaError> {
    let stem = source.file_stem().and_then(|s| s.to_str());
    let stem = stem.ok_or(MediaError::Path)?;
    let extension = Some(batch.settings.format.extension());
    // Taken at once: no other program can put a file there meanwhile, which
    // would be lost.
    let path = numbered(stem, extension, |name| {
        let path = batch.folder.join(name);
        match File::create_new(&path) {
            Ok(_) => Some(Ok(path)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => None,
            Err(error) => Some(Err(error)),
        }
    })
    .unwrap_or_else(|| Err(io::ErrorKind::AlreadyExists.into()))?;
    let info = info_for(&batch.graph.info, stem);
    let result = export(plan, sample_rate, batch.settings, &info, &path, progress);
    if result.is_err() {
        // Still empty, and made above.
        let _ = fs::remove_file(&path);
    }
    result.map(|report| (path, report))
}
