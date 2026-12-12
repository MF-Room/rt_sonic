use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;

/// One reading of the analysis.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Data {
    /// Onset strength of the last hop (spectral flux, divided by 10).
    pub spectral_flux: f32,
    /// Tempo of the beat clock, `None` until a tempo is found or given.
    pub bpm: Option<f32>,
    /// Position within the current beat, in `[0, 1)`: 0 is on the beat.
    pub phase: f32,
    /// Beats counted since the beat clock started.
    pub onset_count: u64,
    /// Times audio was lost so far: the device reported an overrun (on macOS, an audio callback
    /// of the device took too long), or the analysis fell more than 2 s behind.
    pub dropouts: u64,
}

/// State shared by the audio callback, the analysis thread and [`AudioAnalysis`].
#[derive(Default)]
pub(crate) struct Shared {
    /// Last reading of the analysis thread (without `dropouts`).
    pub(crate) data: Mutex<Data>,
    /// Tempo given by the user, taken by the analysis thread.
    pub(crate) bpm_hint: Mutex<Option<f32>>,
    /// Counted by the audio callback and the stream's error callback.
    pub(crate) dropouts: AtomicU64,
    /// Tells the analysis thread to stop.
    pub(crate) stop: AtomicBool,
}

/// Locks `mutex`. The data stays valid even if a thread panicked while holding it.
pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Running analysis of an input device, returned by [`init`](crate::init). Dropping it stops the
/// audio stream and the analysis thread.
pub struct AudioAnalysis {
    shared: Arc<Shared>,
    stream: Option<cpal::Stream>,
    thread: Option<JoinHandle<()>>,
}

impl AudioAnalysis {
    pub(crate) fn new(shared: Arc<Shared>, stream: cpal::Stream, thread: JoinHandle<()>) -> Self {
        Self {
            shared,
            stream: Some(stream),
            thread: Some(thread),
        }
    }

    /// All the values of the last reading, taken together.
    pub fn snapshot(&self) -> Data {
        Data {
            dropouts: self.shared.dropouts.load(Relaxed),
            ..*lock(&self.shared.data)
        }
    }

    /// Onset strength of the last hop.
    pub fn get_spectral_flux(&self) -> f32 {
        self.snapshot().spectral_flux
    }

    /// Tempo of the beat clock, `None` until a tempo is found or given.
    pub fn get_bpm(&self) -> Option<f32> {
        self.snapshot().bpm
    }

    /// Position within the current beat, in `[0, 1)`: 0 is on the beat.
    pub fn get_phase(&self) -> f32 {
        self.snapshot().phase
    }

    /// Beats counted since the beat clock started.
    pub fn get_onset_count(&self) -> u64 {
        self.snapshot().onset_count
    }

    /// Sets the tempo of the beat clock, starting the clock if no tempo was found yet. Use it when
    /// the tempo found is half or double the real one: the clock then follows the measured tempo
    /// closest to the given one, within 10 %. If none is that close, the strongest tempo in the
    /// music takes over after a second, unless it is double or half the given one. A value that is
    /// not a positive number is ignored.
    pub fn set_approximate_bpm_value(&self, approx_bpm: f32) {
        if approx_bpm.is_finite() && approx_bpm > 0.0 {
            *lock(&self.shared.bpm_hint) = Some(approx_bpm);
        }
    }
}

impl Drop for AudioAnalysis {
    fn drop(&mut self) {
        drop(self.stream.take());
        self.shared.stop.store(true, Relaxed);
        if let Some(thread) = self.thread.take() {
            // if it panicked, the panic was already reported
            let _ = thread.join();
        }
    }
}
