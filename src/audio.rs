use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use promptly::prompt_default;
use std::sync::{Arc, Mutex};

use crate::beat_tracker::{BeatTracker, Clock};
use crate::config::Config;
use crate::data::Data;
use crate::error::RTSonicError;
use crate::{
    AudioAnalysis, FFT_SIZE, NOVELTY_SAMPLES, SCORE_FACTOR, SOUND_SAMPLES_PER_NOVELTY_SAMPLE,
};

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
            // advance clock
            if let Some(clock) = beat_tracker.clock.as_mut() {
                let dt =
                    beat_tracker.buffer.new_samples_count as f32 / config.get_sampling_frequency();
                clock.advance(dt);
            }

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
                let detected_bpm = beat_tracker.find_best_bpm(config);

                if let Some(bpm) = detected_bpm {
                    // 60 / bpm -> beat delta in s
                    // SOUND_SAMPLES_PER_NOVELTY_SAMPLE / f -> novelty delta in s
                    let approx_bpm = ((60.0 / bpm)
                        / (SOUND_SAMPLES_PER_NOVELTY_SAMPLE as f32
                            / config.get_sampling_frequency()))
                        as usize;

                    beat_tracker.update(approx_bpm);
                    beat_tracker.previous_bpm_meaures.push_back(bpm);

                    let phase = beat_tracker.compute_phase(config);
                    let bpms_std = beat_tracker.previous_bpms_std();
                    match beat_tracker.clock.as_mut() {
                        None => beat_tracker.clock = Some(Clock::new(bpm, phase)),
                        Some(clock) => clock.update(bpm, phase, 0.001, 0.0001),
                    }
                }

                // update beat data
                let mut audio_data = audio_data.lock().unwrap();
                let clock = beat_tracker.clock.as_ref().unwrap();
                audio_data.phase = clock.get_phase();
                audio_data.bpm = Some(clock.get_bpm());
                audio_data.onset_count = clock.get_onset_count();

                if let Some(external_bpm) = audio_data.approx_bpm.take() {
                    beat_tracker
                        .clock
                        .as_mut()
                        .unwrap()
                        .override_bpm(external_bpm);
                }
            }

            let mut audio_data = audio_data.lock().unwrap();
            audio_data.spectral_flux = sf / 10.0;
        }
    }
}
