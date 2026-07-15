/// Configuration for audio analysis
#[derive(Debug, Clone)]
pub struct Config {
    spectral_flux_min_freq: f32,
    spectral_flux_max_freq: f32,
    min_bpm: u32,
    max_bpm: u32,
    sampling_frequency: f32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            spectral_flux_min_freq: 20.0,
            spectral_flux_max_freq: 20000.0,
            min_bpm: 50,
            max_bpm: 200,
            sampling_frequency: 44100.0,
        }
    }
}

impl Config {
    /// Create a new Config with default values
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the spectral flux frequency range
    pub fn with_spectral_flux_frequency_range(mut self, min_freq: f32, max_freq: f32) -> Self {
        self.spectral_flux_min_freq = min_freq;
        self.spectral_flux_max_freq = max_freq;
        self
    }

    /// Get the spectral flux frequency range
    pub fn get_spectral_flux_frequency_range(&self) -> (f32, f32) {
        (self.spectral_flux_min_freq, self.spectral_flux_max_freq)
    }

    pub fn get_bpm_range(&self) -> (u32, u32) {
        (self.min_bpm, self.max_bpm)
    }

    pub fn get_sampling_frequency(&self) -> f32 {
        self.sampling_frequency
    }
}
