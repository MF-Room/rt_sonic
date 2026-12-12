//! Real-time tempo and beat tracking from an audio input.
//!
//! [`init`] opens an input device and analyses its sound on a thread of its own: the audio callback
//! only hands the samples over, so that it always returns in time. The returned
//! [`AudioAnalysis`] tells the tempo, where the music is within the current beat and how many beats
//! went by, for a light show or a sequencer to follow the music.
//!
//! Every hop of 256 samples (5.8 ms at 44.1 kHz):
//! 1. the spectral flux of the last 1024 samples measures how much new sound just started;
//! 2. the autocorrelation of the last ~11.6 s of spectral flux gives the tempo;
//! 3. a dynamic program finds the beats in that window at this tempo, which gives the phase;
//! 4. a beat clock follows both measurements smoothly, so that it keeps running through breaks.

// TODO:
// - Confidence value.
// - State machine LOCK/SEARCH/HOLD: today a tempo change of more than 10 % is never followed.
// - Weigh low frequencies, so that the beats follow the kicks rather than the hats (the spectral
//   flux frequency range of `Config` can already restrict it).

mod analyzer;
mod audio;
mod beat_tracker;
mod config;
mod data;
mod error;

pub use audio::init;
pub use config::Config;
pub use data::{AudioAnalysis, Data};
pub use error::RTSonicError;

/// Samples in one FFT frame of the spectral flux.
const FFT_SIZE: usize = 1024;
/// Audio samples between two spectral flux values.
const HOP_SIZE: usize = 256;
/// Spectral flux values in which the tempo and the beats are searched (~11.6 s at 44.1 kHz).
const NOVELTY_SAMPLES: usize = 2000;
