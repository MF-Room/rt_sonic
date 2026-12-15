//! Real-time tempo and beat tracking from an audio input.
//!
//! [`init`] opens an input device and analyses its sound on a thread of its own: the audio callback
//! only hands the samples over, so that it always returns in time. The returned
//! [`AudioAnalysis`] tells the tempo, where the music is within the current beat and how many beats
//! went by, for a light show or a sequencer to follow the music.
//!
//! ```no_run
//! use std::thread::sleep;
//! use std::time::Duration;
//!
//! fn main() -> Result<(), rt_sonic::Error> {
//!     // lists the input devices on stdout and asks for one
//!     let analysis = rt_sonic::init(rt_sonic::Config::default(), None)?;
//!     loop {
//!         let data = analysis.snapshot();
//!         if let Some(bpm) = data.bpm {
//!             println!("{bpm:.1} BPM, phase {:.2}, beat {}", data.phase, data.beat_count);
//!         }
//!         sleep(Duration::from_millis(100));
//!     }
//! }
//! ```
//!
//! # How it works
//!
//! Every hop of 256 samples (5.8 ms at 44.1 kHz), the analysis thread:
//! 1. measures how much new sound just started: the spectral flux of the last 1024 samples;
//! 2. finds the candidate tempos in the autocorrelation of the last ~11.6 s of spectral flux, the
//!    latest seconds weighing most: it follows the one closest to the beat clock's tempo, and
//!    switches to another one when its peak stays clearly higher for a second;
//! 3. finds the beats in that window at this tempo with a dynamic program (Müller, FMP C6S3), and
//!    the current tempo and phase from a line through the latest 6 of them;
//! 4. steers a beat clock toward them, so that the readings move smoothly and keep running through
//!    breaks.
//!
//! # Limits
//!
//! - A tempo change takes about 3 s to follow.
//! - The tempo found can be half the real one when a clap or a snare on 2 and 4 is louder than the
//!   kick. For four-on-the-floor music, restricting the spectral flux to the kick, with
//!   [`Config::with_spectral_flux_frequency_range`]`(20.0, 150.0)`, avoids it.
//! - The beat clock never switches to double or half its tempo by itself: give it the right one
//!   with [`AudioAnalysis::set_bpm`].

// TODO: a confidence value for the readings.

mod analyzer;
mod audio;
mod beat_tracker;
mod config;
mod data;
mod error;

pub use audio::init;
pub use config::Config;
pub use data::{AudioAnalysis, Data};
pub use error::Error;

/// Samples in one FFT frame of the spectral flux.
const FFT_SIZE: usize = 1024;
/// Audio samples between two spectral flux values.
const HOP_SIZE: usize = 256;
/// Spectral flux values in which the tempo and the beats are searched (~11.6 s at 44.1 kHz).
const NOVELTY_SAMPLES: usize = 2000;
