use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use promptly::prompt_default;
use std::f32::NEG_INFINITY;
use std::io::{Write, stdout};
use std::iter::zip;
use std::sync::{Arc, Mutex};

use crate::buffer::Buffer;
use crate::config::Config;
use crate::data::Data;
use crate::error::RTSonicError;

fn print_audio_analysis_bars(spectral_flux: f32, energy: f32, bpm: Option<f32>) {
    // Clear three lines by moving to the beginning and clearing three times
    // First clear the current line (BPM line)
    let _ = write!(stdout(), "\r\x1B[K");
    // Move up and clear the energy line
    let _ = write!(stdout(), "\x1B[1A\r\x1B[K");
    // Move up and clear the spectral flux line
    let _ = write!(stdout(), "\x1B[1A\r\x1B[K");

    // Print spectral flux on first line with fixed width padding
    let _ = write!(stdout(), "SF: {:6.2} |", spectral_flux);
    print_value_bar_no_label(spectral_flux);
    let _ = write!(stdout(), "\n");

    // Print energy on second line with fixed width padding
    let _ = write!(stdout(), "E:  {:6.2} |", energy);
    print_value_bar_no_label(energy);
    let _ = write!(stdout(), "\n");

    // Print BPM on third line
    if let Some(bpm_value) = bpm {
        let _ = write!(stdout(), "BPM: {:6.1}", bpm_value);
    } else {
        let _ = write!(stdout(), "BPM: {:6}", "N/A");
    }
    let _ = stdout().flush();
}

fn print_value_bar_no_label(value: f32) {
    // Scale the value to be between -4.0 and 4.0 for display
    // Use a longer bar width of 50 characters for better visibility
    const BAR_WIDTH: usize = 50;
    const MAX_VALUE: f32 = 4.0;
    const MIN_VALUE: f32 = -4.0;

    // Clamp the value to the range [-4.0, 4.0]
    let clamped_value = value.clamp(MIN_VALUE, MAX_VALUE);

    // Calculate bar length for the full range (-4.0 to 4.0)
    // This gives us a center point at 0.0
    let bar_length =
        ((clamped_value - MIN_VALUE) * BAR_WIDTH as f32 / (MAX_VALUE - MIN_VALUE)).round() as usize;

    // Create the bar string with center at 0.0
    let bar = "=".repeat(bar_length);
    let padding = " ".repeat(BAR_WIDTH - bar_length);

    // Print just the bar part (no label)
    let _ = write!(stdout(), "{}{}|", bar, padding);
}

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

    let mut buffer = Buffer::new(
        config.get_fft_size(),
        dev_config.sample_rate(),
        config.get_window_duration(),
        config.get_bpm_window_duration(),
    );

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

fn handle_input(
    samples: &[f32],
    buffer: &mut Buffer,
    audio_data: &Arc<Mutex<Data>>,
    config: &Config,
) {
    // every 2 because stereo
    for &sample in samples.iter().step_by(2) {
        let pos = buffer.pos;
        // apply window
        buffer.input[pos] = sample * buffer.window_fn[pos];
        buffer.pos = pos + 1;
        if buffer.pos == buffer.len {
            let prev_fft = buffer.output.clone();

            buffer.pos = 0;
            buffer.count += 1;
            buffer
                .r2c
                .process_with_scratch(&mut buffer.input, &mut buffer.output, &mut buffer.scratch)
                .unwrap();

            // Compute energy
            let energy = buffer
                .output
                .iter()
                .enumerate()
                .skip(1) // to skip voltage offset
                .map(|(i, amp)| {
                    // compute frequency
                    let f = i as f32 * buffer.sample_rate as f32 / buffer.len as f32;
                    let (energy_min_freq, energy_max_freq) = config.get_energy_frequency_range();
                    if f <= energy_max_freq && f > energy_min_freq {
                        f * amp.norm_sqr()
                    } else {
                        0.0
                    }
                })
                .sum::<f32>()
                / buffer.output.len() as f32;

            // compute spectral flux
            let spectral_flux = zip(&buffer.output, &prev_fft).enumerate().skip(1).fold(
                0.0,
                |val, (i, (cur, prev))| {
                    let f = i as f32 * buffer.sample_rate as f32 / buffer.len as f32;
                    let (spectral_flux_min_freq, spectral_flux_max_freq) =
                        config.get_spectral_flux_frequency_range();
                    if f <= spectral_flux_max_freq && f > spectral_flux_min_freq {
                        0.0f32.max(cur.norm() - prev.norm()) + val
                    } else {
                        val
                    }
                },
            );

            // compute BPM spectral flux
            let bpm_sf = zip(&buffer.output, &prev_fft).enumerate().skip(1).fold(
                0.0,
                |val, (i, (cur, prev))| {
                    let f = i as f32 * buffer.sample_rate as f32 / buffer.len as f32;
                    let (bpm_min_freq, bpm_max_freq) = config.get_bpm_frequency_range();
                    if f <= bpm_max_freq && f > bpm_min_freq {
                        0.0f32.max(cur.norm() - prev.norm()) + val
                    } else {
                        val
                    }
                },
            );

            // update mean, sd and stat_window
            let tmp_inv = 1.0 / (buffer.stat_window_size) as f32;

            // Initialization
            if buffer.count <= buffer.stat_window_size as u64 {
                buffer.spectral_flux_window.push_front(spectral_flux);
                buffer.spectral_flux_mean += tmp_inv * spectral_flux;
                buffer.spectral_flux_var += tmp_inv * spectral_flux.powi(2);

                buffer.energy_window.push_front(energy);
                buffer.energy_mean += tmp_inv * energy;
                buffer.energy_var += tmp_inv * energy.powi(2);

                if buffer.count == buffer.stat_window_size as u64 {
                    buffer.spectral_flux_var -= buffer.spectral_flux_mean.powi(2);
                    buffer.energy_var -= buffer.energy_mean.powi(2);
                }
            } else {
                let last_val = buffer.spectral_flux_window.pop_back().unwrap();
                buffer.spectral_flux_window.push_front(spectral_flux);
                let cur_mean = buffer.spectral_flux_mean;
                buffer.spectral_flux_mean += tmp_inv * (spectral_flux - last_val);
                buffer.spectral_flux_var += tmp_inv * (spectral_flux.powi(2) - last_val.powi(2))
                    + (cur_mean.powi(2) - buffer.spectral_flux_mean.powi(2));

                let last_val = buffer.energy_window.pop_back().unwrap();
                buffer.energy_window.push_front(energy);
                let cur_mean = buffer.energy_mean;
                buffer.energy_mean += tmp_inv * (energy - last_val);
                buffer.energy_var += tmp_inv * (energy.powi(2) - last_val.powi(2))
                    + (cur_mean.powi(2) - buffer.energy_mean.powi(2));
            }

            // BPM
            let bpm = if buffer.count <= buffer.bpm_window_size as u64 {
                buffer.bpm_input_no_window.push_front(bpm_sf);
                None
            } else {
                buffer.bpm_input_no_window.pop_back().unwrap();
                buffer.bpm_input_no_window.push_front(bpm_sf);
                for i in 0..buffer.bpm_window_size {
                    buffer.bpm_input[i] = buffer.bpm_input_no_window[i] * buffer.bpm_window_fn[i];
                }
                buffer
                    .bpm_r2c
                    .process_with_scratch(
                        &mut buffer.bpm_input,
                        &mut buffer.bpm_output,
                        &mut buffer.bpm_scratch,
                    )
                    .unwrap();

                //get bpm
                let bpm = buffer
                    .bpm_output
                    .iter()
                    .enumerate()
                    .skip(1)
                    .fold((0.0, 0.0), |(f, max), (i, val)| {
                        if val.norm() > max {
                            let f_ = (60 * i) as f32 * buffer.sample_rate as f32
                                / buffer.len as f32
                                / buffer.bpm_window_size as f32;
                            let (min_bpm, max_bpm) = config.get_bpm_range();
                            return if f_ >= min_bpm as f32 && f_ < max_bpm as f32 {
                                (f_, val.norm())
                            } else {
                                (f, max)
                            };
                        }
                        (f, max)
                    })
                    .0;
                Some(bpm)
            };

            //check if there is at least one value above the threshold
            let threshold = 5.0;
            let mut above = false;
            for x in &buffer.output {
                if x.norm() > threshold {
                    above = true;
                    break;
                }
            }

            let spectral_flux = if above && buffer.spectral_flux_var != 0.0 {
                (spectral_flux - buffer.spectral_flux_mean) / buffer.spectral_flux_var.sqrt()
            } else {
                NEG_INFINITY
            };

            let energy = if above && buffer.energy_var != 0.0 {
                (energy - buffer.energy_mean) / buffer.energy_var.sqrt()
            } else {
                NEG_INFINITY
            };

            let mut audio_data = audio_data.lock().unwrap();
            audio_data.spectral_flux = spectral_flux;
            audio_data.bpm_sf = bpm_sf;
            audio_data.energy = energy;
            audio_data.bpm = bpm;

            // Print the spectral flux, energy, and onset counter (overwriting previous output)
            print_audio_analysis_bars(spectral_flux, energy, bpm);

            return;
        }
    }
}
