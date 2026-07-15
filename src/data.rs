use std::sync::{Arc, Mutex};

/// Audio analysis data structure
#[derive(Clone, Default, Debug)]
pub struct Data {
    pub spectral_flux: f32,
    pub bpm: Option<f32>,
    pub phase: f32,
    pub onset_count: u64,
    pub approx_bpm: Option<f32>,
}

/// Main audio analysis structure
pub struct AudioAnalysis {
    data: Arc<Mutex<Data>>,
    _stream: cpal::platform::Stream,
}

impl AudioAnalysis {
    /// Create a new AudioAnalysis instance
    pub(crate) fn new(data: Arc<Mutex<Data>>, stream: cpal::platform::Stream) -> Self {
        Self {
            data,
            _stream: stream,
        }
    }

    /// Get the current audio analysis data
    pub fn get_data(&self) -> Arc<Mutex<Data>> {
        Arc::clone(&self.data)
    }

    /// Get the instantaneous spectral flux
    pub fn get_spectral_flux(&self) -> f32 {
        let data = self.data.lock().unwrap();
        data.spectral_flux
    }

    /// Get the guessed BPM value
    pub fn get_bpm(&self) -> Option<f32> {
        let data = self.data.lock().unwrap();
        data.bpm
    }

    // /// Get the most probable BPM value
    // pub fn get_bpms(&self) -> Vec<f32> {
    //     let data = self.data.lock().unwrap();
    //     data.bpms.clone()
    // }

    /// Get the ratio to next beat
    pub fn get_phase(&self) -> f32 {
        let data = self.data.lock().unwrap();
        data.phase
    }

    pub fn set_approximate_bpm_value(&mut self, approx_bpm: f32) {
        let mut data = self.data.lock().unwrap();
        data.approx_bpm = Some(approx_bpm);
    }

    pub fn get_onset_count(&self) -> u64 {
        let data = self.data.lock().unwrap();
        data.onset_count
    }
}
