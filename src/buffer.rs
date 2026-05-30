use circular_buffer::CircularBuffer;
use realfft::{RealFftPlanner, RealToComplex, num_complex::Complex};
use std::collections::VecDeque;
use std::sync::Arc;

pub const FFT_SIZE: usize = 1024;
pub const ONSET_SAMPLES: usize = 2000;

pub struct Buffer {
    pub current_samples: CircularBuffer<FFT_SIZE, f32>,
    pub input: Vec<f32>,
    pub output: Vec<Complex<f32>>,
    pub scratch: Vec<Complex<f32>>,
    pub window_fn: Vec<f32>,
    pub r2c: Arc<dyn RealToComplex<f32>>,
    pub count: u64,
    pub stat_window_size: usize,
    pub spectral_flux_window: VecDeque<f32>,
    pub spectral_flux_mean: f32,
    pub spectral_flux_var: f32,
    pub energy_window: VecDeque<f32>,
    pub energy_mean: f32,
    pub energy_var: f32,
    pub sample_rate: u32,
    pub new_samples_count: u32,

    pub onset_envelope: CircularBuffer<ONSET_SAMPLES, f32>,
    pub bpm_r2c: Arc<dyn RealToComplex<f32>>,
    pub onset_input: Vec<f32>,
    pub onset_output: Vec<Complex<f32>>,
    pub onset_scratch: Vec<Complex<f32>>,

    pub fft_planner: RealFftPlanner<f32>,
}

impl Buffer {
    pub fn new(sample_rate: u32, window_duration: u32) -> Self {
        let mut fft_planner = RealFftPlanner::<f32>::new();
        let r2c = fft_planner.plan_fft_forward(FFT_SIZE);
        let current_samples = CircularBuffer::new();
        let input = r2c.make_input_vec();
        let output = r2c.make_output_vec();
        let scratch = r2c.make_scratch_vec();

        let bpm_r2c = fft_planner.plan_fft_forward(ONSET_SAMPLES);
        let onset_envelope = CircularBuffer::new();
        let onset_input = bpm_r2c.make_input_vec();
        let onset_output = bpm_r2c.make_output_vec();
        let onset_scratch = bpm_r2c.make_scratch_vec();

        let hanning_window = (0..input.len())
            .map(|i| {
                0.5 * (1.0
                    - ((2.0 * std::f32::consts::PI * i as f32) / (input.len() - 1) as f32).cos())
            })
            .collect();

        let stat_window_size = sample_rate as usize * window_duration as usize / FFT_SIZE;

        Self {
            fft_planner,
            current_samples,
            input,
            output,
            scratch,
            r2c,
            count: 0,
            window_fn: hanning_window,
            stat_window_size,
            spectral_flux_window: VecDeque::new(),
            spectral_flux_mean: 0.0,
            spectral_flux_var: 0.0,
            energy_window: VecDeque::new(),
            energy_mean: 0.0,
            energy_var: 0.0,
            sample_rate,
            new_samples_count: 0,
            onset_envelope,
            bpm_r2c,
            onset_input,
            onset_output,
            onset_scratch,
        }
    }

    pub fn reset(&mut self) {
        self.count = 0;
        self.spectral_flux_window.clear();
        self.spectral_flux_mean = 0.0;
        self.spectral_flux_var = 0.0;
        self.energy_window.clear();
        self.energy_mean = 0.0;
        self.energy_var = 0.0;
    }
}
