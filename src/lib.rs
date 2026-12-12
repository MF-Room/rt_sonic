//! Real-time tempo and beat tracking from an audio input.
//!
//! [`init`] opens an input device and analyses its sound on a thread of its own: the audio callback
//! only hands the samples over, so that it always returns in time. The returned
//! [`AudioAnalysis`] tells the tempo, where the music is within the current beat and how many beats
//! went by, for a light show or a sequencer to follow the music.
//!
//! Every hop of 256 samples (5.8 ms at 44.1 kHz):
//! 1. the spectral flux of the last 1024 samples measures how much new sound just started;
//! 2. the autocorrelation of the last ~11.6 s of spectral flux, the latest seconds weighing most,
//!    gives the candidate tempos: the one closest to the beat clock's is followed, another one
//!    takes over when its peak stays clearly higher for a second;
//! 3. a dynamic program finds the beats in that window at this tempo, and a line through the
//!    latest 6 of them gives the current tempo and phase;
//! 4. a beat clock follows them smoothly, so that it keeps running through breaks.

// TODO:
// - Confidence value.
// - Octave errors: the clock never switches to double or half its tempo, and a clap on 2 and 4
//   that weighs more than the kick in the spectral flux makes it lock on half the tempo.
// - Weigh low frequencies, so that the beats follow the kicks rather than the hats and claps (the
//   spectral flux frequency range of `Config` can already restrict it, e.g. to 20-150 Hz).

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
