/// Settings of the analysis.
#[derive(Debug, Clone)]
pub struct Config {
    spectral_flux_min_freq: f32,
    spectral_flux_max_freq: f32,
    min_bpm: f32,
    max_bpm: f32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            spectral_flux_min_freq: 20.0,
            spectral_flux_max_freq: 20000.0,
            min_bpm: 50.0,
            max_bpm: 200.0,
        }
    }
}

impl Config {
    /// Creates a config with the default values: spectral flux over 20 Hz–20 kHz, tempo within
    /// 50–200 BPM.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the frequency range, in Hz, whose onsets are tracked (min excluded, max included).
    ///
    /// # Panics
    ///
    /// If `min_freq` is not below `max_freq`.
    pub fn with_spectral_flux_frequency_range(mut self, min_freq: f32, max_freq: f32) -> Self {
        assert!(min_freq < max_freq, "empty spectral flux frequency range");
        self.spectral_flux_min_freq = min_freq;
        self.spectral_flux_max_freq = max_freq;
        self
    }

    /// Sets the range of tempos, in BPM, that can be detected (both excluded).
    ///
    /// # Panics
    ///
    /// If `min_bpm` is not positive or not below `max_bpm`.
    pub fn with_bpm_range(mut self, min_bpm: f32, max_bpm: f32) -> Self {
        assert!(0.0 < min_bpm && min_bpm < max_bpm, "invalid BPM range");
        self.min_bpm = min_bpm;
        self.max_bpm = max_bpm;
        self
    }

    /// Frequency range, in Hz, whose onsets are tracked.
    pub fn get_spectral_flux_frequency_range(&self) -> (f32, f32) {
        (self.spectral_flux_min_freq, self.spectral_flux_max_freq)
    }

    /// Range of tempos, in BPM, that can be detected.
    pub fn get_bpm_range(&self) -> (f32, f32) {
        (self.min_bpm, self.max_bpm)
    }
}
