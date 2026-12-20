//! Graph model, nodes, engine and DSP. No UI and no FFmpeg here.

pub mod audio;
pub mod graph;
pub mod project;

pub use audio::{AudioBuffer, DEFAULT_SAMPLE_RATE};
pub use graph::{Connection, Graph, GraphError, Node, NodeKind, Port, creates_cycle};
pub use project::{ProjectError, load, save};
