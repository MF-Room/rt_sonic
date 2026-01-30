use realfft::{RealFftPlanner, RealToComplex, num_complex::Complex};
use std::collections::VecDeque;
use std::sync::Arc;

pub struct Buffer {
    pub input: Vec<f32>,
    pub output: Vec<Complex<f32>>,
    pub scratch: Vec<Complex<f32>>,
    pub window: Vec<f32>,
    pub pos: usize,
    pub len: usize,
    pub r2c: Arc<dyn RealToComplex<f32>>,
    pub count: u64,
    pub stat_window_size: usize,
    pub spectral_flux_window: VecDeque<f32>,
    pub spectral_flux_mean: f32,
    pub spectral_flux_var: f32,
    pub energy_window: VecDeque<f32>,
    pub energy_mean: f32,
    pub energy_var: f32,
    pub prev_energy: f32,
    pub sample_rate: u32,
}

impl Buffer {
    pub fn new(fft_size: usize, sample_rate: u32, window_duration: u32) -> Self {
        let mut real_planner = RealFftPlanner::<f32>::new();
        let r2c = real_planner.plan_fft_forward(fft_size);
        let input = r2c.make_input_vec();
        let output = r2c.make_output_vec();
        let scratch = r2c.make_scratch_vec();
        let hanning_window = (0..input.len())
            .map(|i| {
                0.5 * (1.0
                    - ((2.0 * std::f32::consts::PI * i as f32) / (input.len() - 1) as f32).cos())
            })
            .collect();

        let stat_window_size = sample_rate as usize * window_duration as usize / fft_size;

        Self {
            input,
            output,
            scratch,
            len: fft_size,
            pos: 0,
            r2c,
            count: 0,
            window: hanning_window,
            stat_window_size,
            spectral_flux_window: VecDeque::new(),
            spectral_flux_mean: 0.0,
            spectral_flux_var: 0.0,
            energy_window: VecDeque::new(),
            energy_mean: 0.0,
            energy_var: 0.0,
            prev_energy: 0.0,
            sample_rate,
        }
    }

    pub fn reset(&mut self) {
        self.pos = 0;
        self.count = 0;
        self.spectral_flux_window.clear();
        self.spectral_flux_mean = 0.0;
        self.spectral_flux_var = 0.0;
        self.energy_window.clear();
        self.energy_mean = 0.0;
        self.energy_var = 0.0;
    }
}
