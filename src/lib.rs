// Main library module that re-exports all public items
mod audio;
mod beat_tracker;
mod buffer;
mod config;
mod data;
mod display;
mod error;

pub use audio::init;
pub use buffer::Buffer;
pub use config::Config;
pub use data::AudioAnalysis;
pub use display::*;
pub use error::RTSonicError;

pub const FFT_SIZE: usize = 1024;
pub const NOVELTY_SAMPLES: usize = 2000;
pub const MIN_BPM: f32 = 50.0;
pub const MAX_BPM: f32 = 200.0;
pub const SCORE_FACTOR: f32 = 10.0;
pub const SOUND_SAMPLES_PER_NOVELTY_SAMPLE: usize = 256;

// TODO:
// - Confidence
// - State machine -> LOCK/SEARCH/HOLD
// - Use low frequencies for beat tracking, so that it catches kicks rather than hats. Maybe ponderation.
// - Cleanup
// - Check perf
