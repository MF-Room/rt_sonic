use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use itertools::Itertools;
use promptly::prompt_default;
use realfft::num_complex::Complex32;
use std::sync::{Arc, Mutex};

use crate::buffer::{Buffer, FFT_SIZE, ONSET_SAMPLES};
use crate::config::Config;
use crate::data::Data;
use crate::error::RTSonicError;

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
    buffer.onset_input = buffer.onset_envelope.iter().copied().collect();
    buffer
        .bpm_r2c
        .process_with_scratch(
            &mut buffer.onset_input,
            &mut buffer.onset_output,
            &mut buffer.onset_scratch,
        )
        .unwrap();

    let c2r = buffer.fft_planner.plan_fft_inverse(ONSET_SAMPLES);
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
        .filter(|(bpm, _)| *bpm < 180.0 && *bpm > 60.0)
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

    let bpm = output
        .iter()
        .enumerate()
        .skip(1)
        .map(|(i, a)| {
            let t = i as f32 * 256.0 / config.get_sampling_frequency();
            let bpm = 60.0 / t;
            (bpm, a)
        })
        .filter(|(bpm, _)| *bpm < 180.0 && *bpm > 60.0)
        .max_by(|(_, a1), (_, a2)| a1.total_cmp(a2))
        .unwrap()
        .0;

    audio_data.bpm = Some(bpm);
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

            buffer.onset_envelope.push_back(sf);

            if buffer.onset_envelope.len() == ONSET_SAMPLES {
                bpm_estimation(buffer, audio_data, config);
            }

            let mut audio_data = audio_data.lock().unwrap();
            audio_data.spectral_flux = sf / 10.0;
        }
    }
}
