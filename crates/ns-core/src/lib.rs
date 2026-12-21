//! Graph model, nodes, engine and DSP. No UI and no FFmpeg here.

pub mod analysis;
pub mod audio;
pub mod effects;
pub mod engine;
pub mod graph;
pub mod project;
pub mod transport;

pub use audio::{AudioBuffer, DEFAULT_SAMPLE_RATE};
pub use engine::Plan;
pub use graph::{
    Connection, FilterMode, Graph, GraphError, MAX_INPUTS, Node, NodeKind, Port, creates_cycle,
};
pub use project::{ProjectError, load, save};
pub use transport::Transport;
