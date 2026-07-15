use circular_buffer::CircularBuffer;
use itertools::Itertools;
use realfft::num_complex::Complex32;
use realfft::num_traits::Euclid;
use std::vec;

use crate::buffer::Buffer;
use crate::config::Config;
use crate::{MAX_BPM, MIN_BPM, NOVELTY_SAMPLES, SOUND_SAMPLES_PER_NOVELTY_SAMPLE};

fn compute_penalty(n: usize, beat_ref: usize, factor: f32) -> Vec<f32> {
    (1..n)
        .map(|i| -(i as f32 / beat_ref as f32).log2().powi(2) * factor)
        .collect()
}

pub struct Clock {
    bpm: f32,
    // phase is within [0,1]
    phase: f32,
    onset_count: u64,
}

impl Clock {
    pub fn new(bpm: f32, phase: f32) -> Self {
        Clock {
            bpm,
            phase,
            onset_count: 0,
        }
    }
    pub fn advance(&mut self, dt: f32) {
        let frequency = self.bpm / 60.0;
        let (onset_increment, new_phase) = (self.phase + dt * frequency).div_rem_euclid(&1.0);
        self.phase = new_phase;
        self.onset_count += onset_increment as u64;
    }
    pub fn get_phase(&self) -> f32 {
        self.phase as f32
    }
    pub fn get_bpm(&self) -> f32 {
        self.bpm
    }
    pub fn get_onset_count(&self) -> u64 {
        self.onset_count
    }
    pub fn update(&mut self, bpm: f32, phase: f32, kbpm: f32, kphase: f32) {
        self.bpm += kbpm * (bpm - self.bpm);
        self.phase += kphase * (phase - self.phase);
    }
    pub fn override_bpm(&mut self, bpm: f32) {
        self.bpm = bpm;
    }
}

pub struct BeatTracker<const N: usize> {
    pub clock: Option<Clock>,
    scores: CircularBuffer<N, f32>,
    previous_beats: CircularBuffer<N, Option<usize>>,
    current_bpm_offset: usize,
    factor: f32,
    novelty: CircularBuffer<N, f32>,
    pub buffer: Buffer,
    pub previous_bpm_meaures: CircularBuffer<100, f32>,
}

impl<const N: usize> BeatTracker<N> {
    pub fn new(score_factor: f32) -> Self {
        Self {
            clock: None,
            scores: CircularBuffer::new(),
            previous_beats: CircularBuffer::new(),
            current_bpm_offset: 0,
            factor: score_factor,
            novelty: CircularBuffer::new(),
            buffer: Buffer::new(),
            previous_bpm_meaures: CircularBuffer::new(),
        }
    }

    pub fn is_ready(&self) -> bool {
        self.novelty.len() == N
    }

    fn normalize_novelty(&self) -> Vec<f32> {
        let novelty_max = self.novelty.iter().max_by(|a, b| a.total_cmp(b)).unwrap();
        self.novelty.iter().map(|s| s / novelty_max).collect_vec()
    }

    fn init(&mut self, bpm: usize) {
        self.current_bpm_offset = bpm;

        let n = self.novelty.len();
        assert_eq!(n, N);

        let penalty = compute_penalty(n, self.current_bpm_offset, self.factor);
        self.scores.fill(0.0);
        self.previous_beats.fill(None);

        let novelty = self.normalize_novelty();

        self.scores[0] = novelty[0];

        // dynamic programming algorithm
        // https://www.audiolabs-erlangen.de/resources/MIR/FMP/C6/C6S3_BeatTracking.html
        (1..n).for_each(|i| {
            // compute best score for a beat at i
            let (best_idx, best_score) = (0..i)
                .map(|j| (j, self.scores[j] + penalty[i - j - 1]))
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .unwrap();

            if best_score <= 0.0 {
                // first beat of sequence
                self.scores[i] = novelty[i];
                self.previous_beats[i] = None;
            } else {
                self.scores[i] = novelty[i] + best_score;
                self.previous_beats[i] = Some(best_idx);
            }
        });
    }

    pub fn push_new_sample(&mut self, new_novelty_sample: f32) {
        self.novelty.push_back(new_novelty_sample);
    }

    pub fn update(&mut self, bpm: usize) {
        self.init(bpm);
        return;

        let diff = bpm as f32 / self.current_bpm_offset as f32;
        if diff > 1.05 || diff < 0.95 {
            // bpm too different, reset
            self.init(bpm);
            return;
        }

        // update scores and previous beats
        self.previous_beats.iter_mut().for_each(|previous_beat| {
            if let Some(b) = previous_beat {
                if *b == 0 {
                    *previous_beat = None;
                } else {
                    *b -= 1;
                }
            }
        });

        // avoid score divergence
        let min_value = *self.scores.iter().min_by(|a, b| a.total_cmp(b)).unwrap();
        self.scores.iter_mut().for_each(|v| *v -= min_value);

        // beat tracking with just the last step + backtracking
        self.scores.push_back(0.0);
        self.previous_beats.push_back(None);

        let n = self.novelty.len();
        let novelty = self.normalize_novelty();
        assert_eq!(n, N);
        let penalty = compute_penalty(n, bpm, self.factor);

        // compute best score for a beat at i
        let (best_idx, best_score) = (0..n - 1)
            // n-1 -> last index
            // j -> current index
            // -1 because penalty[0] is for a difference of 1
            .map(|j| (j, self.scores[j] + penalty[n - 1 - j - 1]))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();

        if best_score <= 0.0 {
            // first beat of sequence
            // should never happen here, but who knows
            self.scores[n - 1] = novelty[n - 1];
            self.previous_beats[n - 1] = None;
        } else {
            self.scores[n - 1] = novelty[n - 1] + best_score;
            self.previous_beats[n - 1] = Some(best_idx);
        }
    }

    pub fn get_current_beat_sequence(&self) -> Vec<usize> {
        // backtracking
        let first_beat = self
            .scores
            .iter()
            .position_max_by(|a, b| a.total_cmp(b))
            .unwrap();

        let mut beat_sequence = vec![first_beat];

        let mut current_beat = first_beat;

        while self.previous_beats[current_beat].is_some() {
            current_beat = self.previous_beats[current_beat].unwrap();
            beat_sequence.push(current_beat);
        }

        beat_sequence.into_iter().rev().collect()
    }

    fn find_probable_bpms(&mut self, config: &Config, best_n: usize) -> Vec<f32> {
        self.buffer.onset_input = self.novelty.iter().copied().collect();
        self.buffer
            .bpm_r2c
            .process_with_scratch(
                &mut self.buffer.onset_input,
                &mut self.buffer.onset_output,
                &mut self.buffer.onset_scratch,
            )
            .unwrap();

        let c2r = self.buffer.fft_planner.plan_fft_inverse(NOVELTY_SAMPLES);
        let mut input = self
            .buffer
            .onset_output
            .iter()
            .map(|v| Complex32::new(v.norm_sqr(), 0.0))
            .collect_vec();
        let mut output = c2r.make_output_vec();
        let mut scratch = c2r.make_scratch_vec();

        c2r.process_with_scratch(&mut input, &mut output, &mut scratch)
            .unwrap();

        output
            .iter()
            .enumerate()
            .skip(1)
            // i -> bpm
            .map(|(i, &a)| {
                let t = i as f32 * SOUND_SAMPLES_PER_NOVELTY_SAMPLE as f32
                    / config.get_sampling_frequency();
                let bpm = 60.0 / t;
                (bpm, a)
            })
            .filter(|(bpm, _)| *bpm < MAX_BPM && *bpm > MIN_BPM)
            .collect_vec() // (bpm, amplitude) vec
            // take all local minima
            .windows(3)
            .filter(|w| w[1].1 > w[0].1 && w[1].1 > w[2].1)
            .map(|w| w[1].clone())
            .sorted_by(|(_, a1), (_, a2)| a1.total_cmp(a2))
            .rev()
            .map(|(bpm, _)| bpm)
            .take(best_n)
            .collect()
    }

    pub fn find_best_bpm(&mut self, config: &Config) -> Option<f32> {
        // find best 3 bpms
        let probable_bpms = self.find_probable_bpms(config, 3);
        match self.clock.as_ref() {
            None => Some(*probable_bpms.first().unwrap()),
            Some(clock) => {
                let current_bpm = clock.get_bpm();

                // If we have a bpm estimation, take the closest bpm
                let (best_bpm, distance) = probable_bpms
                    .into_iter()
                    .map(|bpm| (bpm, (bpm - current_bpm).abs()))
                    .sorted_by(|(_, v1), (_, v2)| v1.total_cmp(v2))
                    .next()
                    .unwrap();

                if distance / current_bpm < 0.1 {
                    Some(best_bpm)
                } else {
                    None
                }
            }
        }
    }

    fn duration_to_novelty_offset(duration: f32, config: &Config) -> usize {
        (duration / (SOUND_SAMPLES_PER_NOVELTY_SAMPLE as f32 / config.get_sampling_frequency()))
            as usize
    }

    fn novelty_offset_to_duration(offset: usize, config: &Config) -> f32 {
        offset as f32 * SOUND_SAMPLES_PER_NOVELTY_SAMPLE as f32 * config.get_sampling_frequency()
    }

    pub fn compute_phase(&self, config: &Config) -> f32 {
        let beat_sequence = self.get_current_beat_sequence();
        let beat_duration = Self::novelty_offset_to_duration(self.current_bpm_offset, config);

        let phase = beat_sequence
            .iter()
            .map(|b| {
                let timing = Self::novelty_offset_to_duration(*b, config);
                let phase = timing / beat_duration;
                let closest_phase_low = phase.fract();
                let closest_phase_high = closest_phase_low - 1.0;

                if closest_phase_high.abs() < closest_phase_low.abs() {
                    closest_phase_high
                } else {
                    closest_phase_low
                }
            })
            .sum::<f32>()
            / beat_sequence.len() as f32;

        if phase < 0.0 { phase + 1.0 } else { phase }
    }

    pub fn previous_bpms_std(&self) -> f32 {
        let mean =
            self.previous_bpm_meaures.iter().sum::<f32>() / self.previous_bpm_meaures.len() as f32;
        self.previous_bpm_meaures
            .iter()
            .map(|&b| (b - mean).powi(2))
            .sum::<f32>()
            .sqrt()
    }
}

fn beat_tracking(novelty: &[f32], bpm: usize, factor: f32) -> Vec<usize> {
    let n = novelty.len();
    let penalty = compute_penalty(n, bpm, factor);
    let mut scores = vec![0.0; n];
    let mut previous_beats = vec![None; n];

    scores[0] = novelty[0];

    // dynamic programming algorithm
    // https://www.audiolabs-erlangen.de/resources/MIR/FMP/C6/C6S3_BeatTracking.html
    (1..n).for_each(|i| {
        // compute best score for a beat at i
        let (best_idx, best_score) = (0..i)
            .map(|j| (j, scores[j] + penalty[i - j - 1]))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap();

        if best_score <= 0.0 {
            // first beat of sequence
            scores[i] = novelty[i];
            previous_beats[i] = None;
        } else {
            scores[i] = novelty[i] + best_score;
            previous_beats[i] = Some(best_idx);
        }
    });

    // backtracking
    let first_beat = scores
        .iter()
        .position_max_by(|a, b| a.total_cmp(b))
        .unwrap();

    let mut beat_sequence = vec![first_beat];
    let mut current_beat = first_beat;

    while previous_beats[current_beat].is_some() {
        current_beat = previous_beats[current_beat].unwrap();
        beat_sequence.push(current_beat);
    }

    beat_sequence.into_iter().rev().collect()
}

#[test]
fn simple_beat_tracking() {
    let novelty = [0.1, 0.0, 1.0, 0.0, 1.0, 0.8, 0.0, 0.2, 0.4, 1.0, 0.0];
    let beat_sequence = beat_tracking(&novelty, 3, 1.0);
    assert_eq!(&beat_sequence, &[2, 5, 9]);
}

// #[test]
// fn iterative_beat_tracking() {
//     let novelty = [0.1, 0.0, 1.0, 0.0, 1.0, 0.8, 0.0, 0.2, 0.4, 1.0, 0.0];
//     let mut tracker = BeatTracker::<11>::new(1.0);
//     novelty.into_iter().for_each(|v| tracker.push_new_sample(v));
//     tracker.init(3);
//     assert_eq!(tracker.get_current_beat_sequence(), &[2, 5, 9]);
//     tracker.push_new_sample(0.0);
//     tracker.update(3);
//     assert_eq!(tracker.get_current_beat_sequence(), &[1, 4, 8]);
//     tracker.push_new_sample(1.0);
//     tracker.update(3);
//     assert_eq!(tracker.get_current_beat_sequence(), &[0, 3, 7, 10]);
// }
