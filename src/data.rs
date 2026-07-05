use std::sync::{Arc, Mutex};

/// Audio analysis data structure
#[repr(C)]
#[derive(Clone, Default, Debug)]
pub struct Data {
    pub spectral_flux: f32,
    pub bpm_sf: f32,
    pub bpm: Option<f32>,
    pub bpms: Vec<f32>,
    pub ratio_to_next_beat: f32,
    pub top_beat_sequences: Vec<(usize, f32)>,
}

/// Main audio analysis structure
pub struct AudioAnalysis {
    pub data: Arc<Mutex<Data>>,
    _stream: cpal::platform::Stream,
}

impl AudioAnalysis {
    /// Create a new AudioAnalysis instance
    pub fn new(data: Arc<Mutex<Data>>, stream: cpal::platform::Stream) -> Self {
        Self {
            data,
            _stream: stream,
        }
    }

    /// Get the current audio analysis data
    pub fn get_data(&self) -> Arc<Mutex<Data>> {
        Arc::clone(&self.data)
    }

    /// Get the spectral flux value
    pub fn get_spectral_flux(&self) -> f32 {
        let data = self.data.lock().unwrap();
        data.spectral_flux
    }

    /// Get the BPM spectral flux value
    pub fn get_bpm_sf(&self) -> f32 {
        let data = self.data.lock().unwrap();
        data.bpm_sf
    }

    /// Get the BPM value
    pub fn get_bpm(&self) -> Option<f32> {
        let data = self.data.lock().unwrap();
        data.bpm
    }

    /// Get the BPM value
    pub fn get_bpms(&self) -> Vec<f32> {
        let data = self.data.lock().unwrap();
        data.bpms.clone()
    }

    /// Get the ratio to next beat
    pub fn get_ration_to_next_beat(&self) -> f32 {
        let data = self.data.lock().unwrap();
        data.ratio_to_next_beat
    }
}
