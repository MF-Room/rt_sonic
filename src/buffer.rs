use circular_buffer::CircularBuffer;
use realfft::{RealFftPlanner, RealToComplex, num_complex::Complex};
use std::sync::Arc;

use crate::audio::FFT_SIZE;
use crate::audio::NOVELTY_SAMPLES;

pub struct Buffer {
    pub current_samples: CircularBuffer<FFT_SIZE, f32>,
    pub input: Vec<f32>,
    pub output: Vec<Complex<f32>>,
    pub scratch: Vec<Complex<f32>>,
    pub window_fn: Vec<f32>,
    pub r2c: Arc<dyn RealToComplex<f32>>,
    pub count: u64,
    pub new_samples_count: usize,

    pub novelty_fn: CircularBuffer<NOVELTY_SAMPLES, f32>,
    pub bpm_r2c: Arc<dyn RealToComplex<f32>>,
    pub onset_input: Vec<f32>,
    pub onset_output: Vec<Complex<f32>>,
    pub onset_scratch: Vec<Complex<f32>>,

    pub fft_planner: RealFftPlanner<f32>,
}

impl Buffer {
    pub fn new() -> Self {
        let mut fft_planner = RealFftPlanner::<f32>::new();
        let r2c = fft_planner.plan_fft_forward(FFT_SIZE);
        let current_samples = CircularBuffer::new();
        let input = r2c.make_input_vec();
        let output = r2c.make_output_vec();
        let scratch = r2c.make_scratch_vec();

        let bpm_r2c = fft_planner.plan_fft_forward(NOVELTY_SAMPLES);
        let novelty_fn = CircularBuffer::new();
        let onset_input = bpm_r2c.make_input_vec();
        let onset_output = bpm_r2c.make_output_vec();
        let onset_scratch = bpm_r2c.make_scratch_vec();

        let hanning_window = (0..input.len())
            .map(|i| {
                0.5 * (1.0
                    - ((2.0 * std::f32::consts::PI * i as f32) / (input.len() - 1) as f32).cos())
            })
            .collect();

        Self {
            fft_planner,
            current_samples,
            input,
            output,
            scratch,
            r2c,
            count: 0,
            window_fn: hanning_window,
            new_samples_count: 0,
            novelty_fn,
            bpm_r2c,
            onset_input,
            onset_output,
            onset_scratch,
        }
    }

    pub fn reset(&mut self) {
        self.count = 0;
    }
}
