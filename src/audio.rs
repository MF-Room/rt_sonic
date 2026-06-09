use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use itertools::Itertools;
use promptly::prompt_default;
use realfft::num_complex::Complex32;
use std::sync::{Arc, Mutex};

use crate::buffer::Buffer;
use crate::config::Config;
use crate::data::Data;
use crate::error::RTSonicError;

pub const FFT_SIZE: usize = 1024;
pub const NOVELTY_SAMPLES: usize = 2000;
pub const MIN_BPM: f32 = 60.0;
pub const MAX_BPM: f32 = 200.0;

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

    let mut buffer = Buffer::new(dev_config.sample_rate(), config.get_window_duration());

    let err_fn = move |err| {
        eprintln!("an error occurred on stream: {}", err);
    };

    let audio_data = Data::default();
    let audio_data_arc = Arc::new(Mutex::new(audio_data));
    let audio_data_arc1 = audio_data_arc.clone();

    let stream = device.build_input_stream(
        &dev_config.into(),
        move |samples: &[f32], _: &_| handle_input(samples, &mut buffer, &audio_data_arc1, &config),
        err_fn,
        None,
    )?;

    stream.play()?;

    Ok(crate::data::AudioAnalysis::new(audio_data_arc, stream))
}

// todo: make this more readable
fn bpm_estimation(buffer: &mut Buffer, audio_data: &Arc<Mutex<Data>>, config: &Config) {
    buffer.onset_input = buffer.novelty_fn.iter().copied().collect();
    buffer
        .bpm_r2c
        .process_with_scratch(
            &mut buffer.onset_input,
            &mut buffer.onset_output,
            &mut buffer.onset_scratch,
        )
        .unwrap();

    let c2r = buffer.fft_planner.plan_fft_inverse(NOVELTY_SAMPLES);
    let mut input = buffer
        .onset_output
        .iter()
        .map(|v| Complex32::new(v.norm_sqr(), 0.0))
        .collect_vec();
    let mut output = c2r.make_output_vec();
    let mut scratch = c2r.make_scratch_vec();

    c2r.process_with_scratch(&mut input, &mut output, &mut scratch)
        .unwrap();

    let mut audio_data = audio_data.lock().unwrap();

    audio_data.bpms = output
        .iter()
        .enumerate()
        .skip(1)
        // i -> bpm
        .map(|(i, &a)| {
            let t = i as f32 * 256.0 / config.get_sampling_frequency();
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

    // let bpm = output
    //     .iter()
    //     .enumerate()
    //     .skip(1)
    //     .map(|(i, a)| {
    //         let t = i as f32 * 256.0 / config.get_sampling_frequency();
    //         let bpm = 60.0 / t;
    //         (bpm, a)
    //     })
    //     .filter(|(bpm, _)| *bpm < MAX_BPM && *bpm > MIN_BPM)
    //     .max_by(|(_, a1), (_, a2)| a1.total_cmp(a2))
    //     .unwrap()
    //     .0;

    audio_data.bpm = Some(audio_data.bpms[0]);
}

fn handle_input(
    samples: &[f32],
    buffer: &mut Buffer,
    audio_data: &Arc<Mutex<Data>>,
    config: &Config,
) {
    // every 2 because stereo
    for samples_lr in samples.chunks(2) {
        // avg left right channels
        let sample = (samples_lr[0] + samples_lr[1]) * 0.5;

        buffer.current_samples.push_back(sample);
        buffer.new_samples_count += 1;

        if buffer.current_samples.len() >= FFT_SIZE && buffer.new_samples_count >= 256 {
            buffer.new_samples_count = 0;

            let prev_fft = buffer.output.clone();

            buffer.input = buffer
                .current_samples
                .iter()
                .enumerate()
                // apply window
                .map(|(i, &s)| s * buffer.window_fn[i])
                .collect();

            buffer
                .r2c
                .process_with_scratch(&mut buffer.input, &mut buffer.output, &mut buffer.scratch)
                .unwrap();

            // spectral flux
            let sf: f32 = prev_fft
                .iter()
                .zip(&buffer.output)
                .enumerate()
                .skip(1)
                .map(|(i, (prev, curr))| {
                    // todo: split spectral flux for different frequency ranges
                    let _f = i as f32 * buffer.sample_rate as f32 / FFT_SIZE as f32;
                    (curr.norm() - prev.norm()).max(0.0)
                })
                .sum();

            buffer.novelty_fn.push_back(sf);

            if buffer.novelty_fn.len() == NOVELTY_SAMPLES {
                bpm_estimation(buffer, audio_data, config);
            }

            // beat_tracking(&buffer.novelty_fn, approx_bpm);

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
