use circular_buffer::CircularBuffer;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use itertools::Itertools;
use promptly::prompt_default;
use realfft::num_complex::Complex32;
use std::sync::{Arc, Mutex};
use std::vec;

use crate::AudioAnalysis;
use crate::buffer::Buffer;
use crate::config::Config;
use crate::data::Data;
use crate::error::RTSonicError;

pub const FFT_SIZE: usize = 1024;
pub const NOVELTY_SAMPLES: usize = 2000;
pub const MIN_BPM: f32 = 50.0;
pub const MAX_BPM: f32 = 200.0;
pub const SCORE_FACTOR: f32 = 100.0;
pub const SOUND_SAMPLES_PER_NOVELTY_SAMPLE: usize = 256;

// TODO:
// - Proper internal clock
// - Use low frequencies for beat tracking, so that it catches kicks rather than hats. Maybe ponderation.
// - Cleanup
// - Check perf

pub fn init(
    config: Config,
    device_id: Option<u32>,
) -> Result<crate::data::AudioAnalysis, RTSonicError> {
    let host = cpal::default_host();
    let devices: Vec<_> = host.input_devices()?.collect();

    for (i, d) in devices.iter().enumerate() {
        println!("[DEVICE {}] {}", i, d.description()?);
    }
    let device_id = device_id
        .map(Ok)
        .unwrap_or_else(|| prompt_default("Select Device Id", 0))? as usize;

    let device = &devices[device_id];
    let dev_config = device.default_input_config()?;

    println!("[DEFAULT AUDIO CONFIG] {:?}", dev_config);

    let mut beat_tracker = BeatTracker::new(SCORE_FACTOR);

    let err_fn = move |err| {
        eprintln!("an error occurred on stream: {}", err);
    };

    let audio_data = Data::default();
    let audio_data_arc = Arc::new(Mutex::new(audio_data));
    let audio_data_arc1 = audio_data_arc.clone();

    let stream = device.build_input_stream(
        &dev_config.into(),
        move |samples: &[f32], _: &_| {
            handle_input(samples, &mut beat_tracker, &audio_data_arc1, &config)
        },
        err_fn,
        None,
    )?;

    stream.play()?;

    Ok(AudioAnalysis::new(audio_data_arc, stream))
}

fn handle_input(
    samples: &[f32],
    beat_tracker: &mut BeatTracker<NOVELTY_SAMPLES>,
    audio_data: &Arc<Mutex<Data>>,
    config: &Config,
) {
    // every 2 because stereo
    for samples_lr in samples.chunks(2) {
        // avg left right channels
        let sample = (samples_lr[0] + samples_lr[1]) * 0.5;

        beat_tracker.buffer.current_samples.push_back(sample);
        beat_tracker.buffer.new_samples_count += 1;

        if beat_tracker.buffer.current_samples.len() >= FFT_SIZE
            && beat_tracker.buffer.new_samples_count >= SOUND_SAMPLES_PER_NOVELTY_SAMPLE
        {
            beat_tracker.buffer.new_samples_count = 0;

            let prev_fft = beat_tracker.buffer.output.clone();

            beat_tracker.buffer.input = beat_tracker
                .buffer
                .current_samples
                .iter()
                .enumerate()
                // apply window
                .map(|(i, &s)| s * beat_tracker.buffer.window_fn[i])
                .collect();

            beat_tracker
                .buffer
                .r2c
                .process_with_scratch(
                    &mut beat_tracker.buffer.input,
                    &mut beat_tracker.buffer.output,
                    &mut beat_tracker.buffer.scratch,
                )
                .unwrap();

            // spectral flux
            let sf: f32 = prev_fft
                .iter()
                .zip(&beat_tracker.buffer.output)
                .enumerate()
                .skip(1)
                .map(|(i, (prev, curr))| {
                    // todo: split spectral flux for different frequency ranges
                    let _f = i as f32 * config.get_sampling_frequency() as f32 / FFT_SIZE as f32;
                    (curr.norm() - prev.norm()).max(0.0)
                })
                .sum();

            beat_tracker.push_new_sample(sf);

            if beat_tracker.is_ready() {
                beat_tracker.find_probable_bpms(config);
                beat_tracker.find_best_bpm(audio_data.lock().unwrap().approx_bpm.take());

                let bpm = beat_tracker.bpm.unwrap();

                // 60 / bpm -> beat delta in s
                // SOUND_SAMPLES_PER_NOVELTY_SAMPLE / f -> novelty delta in s
                let approx_bpm = ((60.0 / bpm)
                    / (SOUND_SAMPLES_PER_NOVELTY_SAMPLE as f32 / config.get_sampling_frequency()))
                    as usize;

                beat_tracker.update(approx_bpm);
                let beats = beat_tracker.get_current_beat_sequence(audio_data.clone());

                // compute time to next beat, convert to [0, 1] range
                let ratio_to_next_beat = (beats.iter().rev().skip(1).next().unwrap()
                    + 2 * approx_bpm
                    - NOVELTY_SAMPLES) as f32
                    / approx_bpm as f32;

                let mut audio_data = audio_data.lock().unwrap();
                audio_data.ratio_to_next_beat = ratio_to_next_beat;
                audio_data.bpm = Some(bpm);
            }

            let mut audio_data = audio_data.lock().unwrap();
            audio_data.spectral_flux = sf / 10.0;
        }
    }
}

fn compute_penalty(n: usize, beat_ref: usize, factor: f32) -> Vec<f32> {
    (1..n)
        .map(|i| -(i as f32 / beat_ref as f32).log2().powi(2) * factor)
        .collect()
}

pub struct BeatTracker<const N: usize> {
    scores: CircularBuffer<N, f32>,
    previous_beats: CircularBuffer<N, Option<usize>>,
    factor: f32,
    novelty: CircularBuffer<N, f32>,
    current_bpm: usize,
    bpms: Vec<f32>,
    bpm: Option<f32>,
    buffer: Buffer,
}

impl<const N: usize> BeatTracker<N> {
    pub fn new(score_factor: f32) -> Self {
        Self {
            scores: CircularBuffer::new(),
            previous_beats: CircularBuffer::new(),
            factor: score_factor,
            novelty: CircularBuffer::new(),
            current_bpm: 0,
            bpm: None,
            bpms: vec![],
            buffer: Buffer::new(),
        }
    }

    fn is_ready(&self) -> bool {
        self.novelty.len() == N
    }
    fn normalize_novelty(&self) -> Vec<f32> {
        let novelty_max = self.novelty.iter().max_by(|a, b| a.total_cmp(b)).unwrap();
        self.novelty.iter().map(|s| s / novelty_max).collect_vec()
    }

    fn init(&mut self, bpm: usize) {
        self.current_bpm = bpm;

        let n = self.novelty.len();
        assert_eq!(n, N);

        let penalty = compute_penalty(n, self.current_bpm, self.factor);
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

    fn push_new_sample(&mut self, new_novelty_sample: f32) {
        self.novelty.push_back(new_novelty_sample);
    }

    fn update(&mut self, bpm: usize) {
        let diff = bpm as f32 / self.current_bpm as f32;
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

    fn get_current_beat_sequence(&mut self, audio_data: Arc<Mutex<Data>>) -> Vec<usize> {
        let sorted_beats = self
            .scores
            .iter()
            .enumerate()
            .sorted_by(|a, b| a.1.total_cmp(b.1));

        {
            let mut audio_data = audio_data.lock().unwrap();
            audio_data.top_beat_sequences = sorted_beats
                .rev()
                .take(5)
                .map(|(i, v)| (i, v.to_owned()))
                .collect_vec();
        }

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

    // todo: make this more readable
    fn find_probable_bpms(&mut self, config: &Config) {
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

        self.bpms = output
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
            .take(5)
            .collect_vec();
    }

    fn find_best_bpm(&mut self, external_bpm_estimation: Option<f32>) {
        let bpm_estimation = external_bpm_estimation.or(self.bpm);

        // If we have a bpm estimation, take the closest bpm within a 15 bpm range
        if let Some(bpm_estimation_inner) = bpm_estimation {
            let (best_bpm, distance) = self
                .bpms
                .iter()
                .map(|&bpm| (bpm, (bpm - bpm_estimation_inner).abs()))
                .sorted_by(|(_, v1), (_, v2)| v1.total_cmp(v2))
                .next()
                .unwrap();

            if distance < 10.0 {
                self.bpm = Some(best_bpm);
            } else {
                self.bpm = bpm_estimation;
            }

            return;
        }

        // Otherwise, take the best bpm
        self.bpm = Some(*self.bpms.first().unwrap());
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
