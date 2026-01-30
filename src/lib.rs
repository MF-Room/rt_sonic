// Main library module that re-exports all public items
mod error;
mod config;
mod audio;
mod buffer;
mod data;

pub use error::RTSonicError;
pub use config::Config;
pub use audio::init;
pub use data::AudioAnalysis;
pub use buffer::Buffer;