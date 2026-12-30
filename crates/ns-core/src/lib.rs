//! Graph model, nodes, engine and DSP. No UI and no FFmpeg here.

pub mod analysis;
pub mod audio;
pub mod denoise;
pub mod effects;
pub mod engine;
pub mod graph;
pub mod info;
pub mod loudness;
pub mod normalize;
pub mod project;
pub mod replace;
pub mod stop;
pub mod synth;
pub mod transport;

pub use audio::{AudioBuffer, DEFAULT_SAMPLE_RATE};
pub use engine::Plan;
pub use graph::{
    Connection, DenoiseMode, FilterMode, Graph, GraphError, LoopLength, MAX_INPUTS, Measure, Node,
    NodeKind, NoiseColor, Port, PortKind, Waveshape, creates_cycle,
};
pub use info::{Chapter, Info};
pub use project::{
    Opened, ProjectError, Stamp, from_text, load, load_backup, numbered, open, save, save_backup,
    stamp, to_text,
};
pub use replace::replace;
pub use stop::Stop;
pub use transport::Transport;
