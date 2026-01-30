use std::sync::{Arc, Mutex};

/// Audio analysis data structure
#[repr(C)]
#[derive(Copy, Clone, Default, Debug)]
pub struct Data {
    pub onset_counter: u32,
    pub spectral_flux: f32,
    pub energy: f32,
}

/// Main audio analysis structure
pub struct AudioAnalysis {
    data: Arc<Mutex<Data>>,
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
    
    /// Get the energy value
    pub fn get_energy(&self) -> f32 {
        let data = self.data.lock().unwrap();
        data.energy
    }
    
    /// Get the onset counter value
    pub fn get_onset_counter(&self) -> u32 {
        let data = self.data.lock().unwrap();
        data.onset_counter
    }
}