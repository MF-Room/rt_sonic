use core::f32::consts::PI;
use cpal::{
    BuildStreamError, DefaultStreamConfigError, DeviceNameError, DevicesError, PlayStreamError,
    platform::Stream,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use crossterm::{ExecutableCommand, cursor, terminal};
use promptly::{ReadlineError, prompt_default};
use realfft::{RealFftPlanner, RealToComplex, num_complex::Complex};
use std::collections::VecDeque;
use std::io::{Write, stdout};
use std::iter::zip;
use std::sync::{Arc, Mutex};
use thiserror::Error;

#[derive(Error, Debug)]
pub enum RTSonicError {
    #[error("Devices Error [{}: {}]", file!(), line!())]
    Devices(#[from] DevicesError),
    #[error("Readline Error [{}: {}]", file!(), line!())]
    ReadLine(#[from] ReadlineError),
    #[error("Device Name Error [{}: {}]", file!(), line!())]
    DeviceName(#[from] DeviceNameError),
    #[error("Default Stream Config Error [{}: {}]", file!(), line!())]
    DefaultStreamConfig(#[from] DefaultStreamConfigError),
    #[error("Play Stream Error [{}: {}]", file!(), line!())]
    PlayStream(#[from] PlayStreamError),
    #[error("Build Stream Error [{}: {}]", file!(), line!())]
    BuildStream(#[from] BuildStreamError),
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct Data {
    pub onset_counter: u32,
    pub spectral_flux: f32,
}

pub struct AudioAnalysis {
    data: Arc<Mutex<Data>>,
    _stream: Stream,
}

impl AudioAnalysis {}

pub struct Config {
    fft_size: usize,
    window_duration: u32, //in seconds
    energy_min_freq: f32,
    energy_max_freq: f32,
    spectral_flux_min_freq: f32,
    spectral_flux_max_freq: f32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            fft_size: 2048, //TODO: look if there is not a way to automatize the selection of this,
            //maybe based on the sampling rate, in order to get the smallest
            //frequency
            window_duration: 10,
            energy_min_freq: 20.0,
            energy_max_freq: 20000.0,
            spectral_flux_min_freq: 20.0,
            spectral_flux_max_freq: 20000.0,
        }
    }
}

impl Config {}

struct Buffer {
    input: Vec<f32>,
    output: Vec<Complex<f32>>,
    scratch: Vec<Complex<f32>>,
    window: Vec<f32>,
    pos: usize,
    len: usize,
    r2c: Arc<dyn RealToComplex<f32>>,
    count: u64,
    stat_window_size: usize,
    spectral_flux_window: VecDeque<f32>,
    spectral_flux_mean: f32,
    spectral_flux_var: f32,
    energy_window: VecDeque<f32>,
    energy_mean: f32,
    energy_var: f32,
    sample_rate: u32,
}

pub fn init(config: Config, device_id: Option<u32>) -> Result<AudioAnalysis, RTSonicError> {
    /*
    // For debugging
    let hosts = cpal::available_hosts();
    for h in hosts {
        println!("{:?}", h);
    }
    */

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
    let fft_size = config.fft_size;

    println!("[DEFAULT AUDIO CONFIG] {:?}", dev_config);

    let mut real_planner = RealFftPlanner::<f32>::new();
    let r2c = real_planner.plan_fft_forward(fft_size);
    let input = r2c.make_input_vec();
    let output = r2c.make_output_vec();
    let scratch = r2c.make_scratch_vec();
    let hanning_window = (0..input.len())
        .map(|i| 0.5 * (1.0 - ((2.0 * PI * i as f32) / (input.len() - 1) as f32).cos()))
        .collect();

    let sample_rate = dev_config.sample_rate();
    let mut buffer = Buffer {
        input,
        output,
        scratch,
        len: fft_size,
        pos: 0,
        r2c,
        count: 0,
        window: hanning_window,
        stat_window_size: sample_rate as usize * config.window_duration as usize / fft_size,
        spectral_flux_window: VecDeque::new(),
        spectral_flux_mean: 0.0,
        spectral_flux_var: 0.0,
        energy_window: VecDeque::new(),
        energy_mean: 0.0,
        energy_var: 0.0,
        sample_rate,
    };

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

    Ok(AudioAnalysis {
        data: audio_data_arc,
        _stream: stream,
    })
}

fn handle_input(
    samples: &[f32],
    buffer: &mut Buffer,
    audio_data: &Arc<Mutex<Data>>,
    config: &Config,
) {
    let mut stdout = stdout();
    //TODO: Figure out if it is always stereo
    // every 2 because stereo
    for &sample in samples.iter().step_by(2) {
        let pos = buffer.pos;
        // apply window
        buffer.input[pos] = sample * buffer.window[pos];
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
                    if f <= config.energy_max_freq && f > config.energy_min_freq {
                        f * amp.norm_sqr()
                    } else {
                        0.0
                    }
                })
                .sum::<f32>()
                / buffer.output.len() as f32;

            // compute spectral flux
            let spectral_flux = zip(&buffer.output, prev_fft).enumerate().skip(1).fold(
                0.0,
                |val, (i, (cur, prev))| {
                    let f = i as f32 * buffer.sample_rate as f32 / buffer.len as f32;
                    if f <= config.spectral_flux_max_freq && f > config.spectral_flux_min_freq {
                        0.0f32.max(cur.norm() - prev.norm()) + val
                    } else {
                        0.0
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
                writeln!(stdout, "HELLO").unwrap();
                (spectral_flux - buffer.spectral_flux_mean) / buffer.spectral_flux_var.sqrt()
            } else {
                0.0
            };

            let energy = if above && buffer.energy_var != 0.0 {
                (energy - buffer.energy_mean) / buffer.energy_var.sqrt()
            } else {
                0.0
            };

            /*
                let mut stdout = stdout();
                stdout.execute(cursor::MoveUp(3_u16)).unwrap();
                stdout
                    .execute(terminal::Clear(terminal::ClearType::FromCursorDown))
                    .unwrap();
            */

            let mut audio_data = audio_data.lock().unwrap();
            audio_data.spectral_flux = spectral_flux;
            //writeln!(stdout, "spectral_flux: {}", audio_data.spectral_flux).unwrap();

            if energy > 0.2 {
                audio_data.onset_counter += 1;
            }
            // writeln!(stdout, "energy: {}", energy).unwrap();
            //writeln!(stdout, "signal phase: {}", audio_data.onset_counter).unwrap();
            return;
        }
    }
}
