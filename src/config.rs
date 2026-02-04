/// Configuration for audio analysis
#[derive(Debug, Clone)]
pub struct Config {
    fft_size: usize,
    window_duration: u32, //in seconds
    energy_min_freq: f32,
    energy_max_freq: f32,
    spectral_flux_min_freq: f32,
    spectral_flux_max_freq: f32,
    bpm_min_freq: f32,
    bpm_max_freq: f32,
    bpm_window_duration: u32, //in seconds
    min_bpm: u32,
    max_bpm: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            fft_size: 2048, //TODO: look if there is not a way to automatize the selection of this,
            //maybe based on the sampling rate, in order to get the smallest
            //frequency
            window_duration: 10,
            energy_min_freq: 20.0,
            energy_max_freq: 20000.0,
            spectral_flux_min_freq: 20.0,
            spectral_flux_max_freq: 20000.0,
            bpm_min_freq: 40.0,
            bpm_max_freq: 200.0,
            bpm_window_duration: 15,
            min_bpm: 50,
            max_bpm: 200,
        }
    }
}

impl Config {
    /// Create a new Config with default values
    pub fn new() -> Self {
        Self::default()
    }

    /// Set the FFT size
    pub fn with_fft_size(mut self, size: usize) -> Self {
        self.fft_size = size;
        self
    }

    /// Set the window duration in seconds
    pub fn with_window_duration(mut self, duration: u32) -> Self {
        self.window_duration = duration;
        self
    }

    /// Set the energy frequency range
    pub fn with_energy_frequency_range(mut self, min_freq: f32, max_freq: f32) -> Self {
        self.energy_min_freq = min_freq;
        self.energy_max_freq = max_freq;
        self
    }

    /// Set the spectral flux frequency range
    pub fn with_spectral_flux_frequency_range(mut self, min_freq: f32, max_freq: f32) -> Self {
        self.spectral_flux_min_freq = min_freq;
        self.spectral_flux_max_freq = max_freq;
        self
    }

    /// Set the onset BPM frequency range
    pub fn with_bpm_frequency_range(mut self, min_freq: f32, max_freq: f32) -> Self {
        self.bpm_min_freq = min_freq;
        self.bpm_max_freq = max_freq;
        self
    }

    /// Get the FFT size
    pub fn get_fft_size(&self) -> usize {
        self.fft_size
    }

    /// Get the window duration
    pub fn get_window_duration(&self) -> u32 {
        self.window_duration
    }

    /// Get the bpm window duration
    pub fn get_bpm_window_duration(&self) -> u32 {
        self.bpm_window_duration
    }

    /// Get the energy frequency range
    pub fn get_energy_frequency_range(&self) -> (f32, f32) {
        (self.energy_min_freq, self.energy_max_freq)
    }

    /// Get the spectral flux frequency range
    pub fn get_spectral_flux_frequency_range(&self) -> (f32, f32) {
        (self.spectral_flux_min_freq, self.spectral_flux_max_freq)
    }

    /// Get the BPM frequency range
    pub fn get_bpm_frequency_range(&self) -> (f32, f32) {
        (self.bpm_min_freq, self.bpm_max_freq)
    }

    pub fn get_bpm_range(&self) -> (u32, u32) {
        (self.min_bpm, self.max_bpm)
    }
}
