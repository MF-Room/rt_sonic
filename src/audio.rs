use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;
use std::thread::{self, JoinHandle};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, Sample, SampleFormat, SizedSample, StreamConfig};
use promptly::prompt_default;
use rtrb::{Consumer, Producer, RingBuffer};

use crate::analyzer::Analyzer;
use crate::config::Config;
use crate::data::{AudioAnalysis, Shared, lock};
use crate::error::Error;

/// Audio the ring buffer between the audio callback and the analysis thread holds, in seconds.
const RING_SECONDS: u32 = 2;
/// How long the analysis thread sleeps once it caught up with the audio.
const POLL_INTERVAL: Duration = Duration::from_millis(2);

/// Starts analysing an input device of the default audio host.
///
/// `device_id` is the device's position in the host's list of input devices. Without one, lists
/// the devices on stdout and asks for one on the terminal (0 by default). The device is opened in
/// its default configuration, at any sample rate, channel count and sample format; the device and
/// its configuration are logged at the `info` level with the `log` crate, and so are stream errors
/// other than overruns (counted in [`Data::dropouts`](crate::Data::dropouts)), at the `warn` level.
pub fn init(config: Config, device_id: Option<u32>) -> Result<AudioAnalysis, Error> {
    let host = cpal::default_host();
    let devices: Vec<_> = host.input_devices()?.collect();
    let device_id = match device_id {
        Some(id) => id,
        None => {
            for (i, device) in devices.iter().enumerate() {
                println!("[DEVICE {i}] {}", device.description()?);
            }
            prompt_default("Select Device Id", 0)?
        }
    };
    let device = usize::try_from(device_id)
        .ok()
        .and_then(|i| devices.get(i))
        .ok_or(Error::InvalidDevice(device_id))?;

    let device_config = device.default_input_config()?;
    log::info!(
        "input device {device_id} ({}): {device_config:?}",
        device.description()?
    );

    let sample_rate = device_config.sample_rate();
    let (producer, consumer) = RingBuffer::new((sample_rate * RING_SECONDS) as usize);
    let shared = Arc::new(Shared::default());
    let format = device_config.sample_format();
    let stream_config = device_config.config();
    // one stream type per sample format
    macro_rules! build {
        ($sample:ty) => {
            build_stream::<$sample>(device, stream_config, producer, &shared)
        };
    }
    let stream = match format {
        SampleFormat::I8 => build!(i8),
        SampleFormat::I16 => build!(i16),
        SampleFormat::I24 => build!(cpal::I24),
        SampleFormat::I32 => build!(i32),
        SampleFormat::I64 => build!(i64),
        SampleFormat::U8 => build!(u8),
        SampleFormat::U16 => build!(u16),
        SampleFormat::U24 => build!(cpal::U24),
        SampleFormat::U32 => build!(u32),
        SampleFormat::U64 => build!(u64),
        SampleFormat::F32 => build!(f32),
        SampleFormat::F64 => build!(f64),
        _ => return Err(Error::UnsupportedSampleFormat(format)),
    }?;
    let analyzer = Analyzer::new(sample_rate, &config);
    let thread = spawn_analysis(consumer, analyzer, Arc::clone(&shared)).map_err(Error::Thread)?;
    stream.play()?;

    Ok(AudioAnalysis::new(shared, stream, thread))
}

/// Opens an input stream of samples of type `T`. Its callback only downmixes them into the ring
/// buffer, without locking nor allocating, so that it always returns in time.
fn build_stream<T>(
    device: &cpal::Device,
    config: StreamConfig,
    mut producer: Producer<f32>,
    shared: &Arc<Shared>,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let channels = usize::from(config.channels);
    let data_shared = Arc::clone(shared);
    let error_shared = Arc::clone(shared);
    device.build_input_stream(
        config,
        move |samples: &[T], _: &_| {
            let frames = samples.len() / channels;
            let room = frames.min(producer.slots());
            if room < frames {
                // the analysis fell behind: the rest of this audio is lost
                data_shared.dropouts.fetch_add(1, Relaxed);
            }
            if let Ok(chunk) = producer.write_chunk_uninit(room) {
                chunk.fill_from_iter(downmix(samples, channels));
            }
        },
        move |err| match err.kind() {
            ErrorKind::Xrun => {
                error_shared.dropouts.fetch_add(1, Relaxed);
            }
            _ => log::warn!("audio stream error: {err}"),
        },
        None,
    )
}

/// Starts the thread that analyses the audio of the ring buffer and publishes the readings. It
/// stops when told to, or once the audio callback is gone and the ring buffer is empty.
fn spawn_analysis(
    mut consumer: Consumer<f32>,
    mut analyzer: Analyzer,
    shared: Arc<Shared>,
) -> std::io::Result<JoinHandle<()>> {
    thread::Builder::new()
        .name("rt_sonic".to_string())
        .spawn(move || {
            while !shared.stop.load(Relaxed) {
                // checked before `slots`: audio written before the callback went away is then seen
                let abandoned = consumer.is_abandoned();
                let available = consumer.slots();
                if available == 0 {
                    if abandoned {
                        return;
                    }
                    thread::sleep(POLL_INTERVAL);
                    continue;
                }

                let chunk = consumer
                    .read_chunk(available)
                    .expect("`available` samples are readable");
                let (first, second) = chunk.as_slices();
                analyzer.process(first.iter().chain(second).copied());
                chunk.commit_all();

                if let Some(bpm) = lock(&shared.bpm_hint).take() {
                    analyzer.set_bpm(bpm);
                }
                *lock(&shared.data) = analyzer.data();
            }
        })
}

/// Mono `f32` samples of interleaved frames of `channels` samples: the mean of each frame.
pub(crate) fn downmix<T>(samples: &[T], channels: usize) -> impl Iterator<Item = f32> + '_
where
    T: Sample,
    f32: FromSample<T>,
{
    samples
        .chunks_exact(channels)
        .map(move |frame| frame.iter().map(|&s| f32::from_sample(s)).sum::<f32>() / channels as f32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::analyzer::tests::click_track;

    #[test]
    fn downmix_averages_channels() {
        let stereo = [0.5f32, -0.5, 1.0, 0.0];
        assert_eq!(downmix(&stereo, 2).collect::<Vec<_>>(), [0.0, 0.5]);
        let mono = [0.25f32, 0.75, -1.0];
        assert_eq!(downmix(&mono, 1).collect::<Vec<_>>(), mono);
        let i16_stereo = [i16::MAX, i16::MAX, 0, 0];
        let mixed: Vec<f32> = downmix(&i16_stereo, 2).collect();
        assert!((mixed[0] - 1.0).abs() < 1e-3 && mixed[1] == 0.0);
    }

    #[test]
    fn analysis_thread_reads_the_ring_buffer() {
        let (mut producer, consumer) = RingBuffer::new(48000);
        let shared = Arc::new(Shared::default());
        let analyzer = Analyzer::new(48000, &Config::default());
        let thread = spawn_analysis(consumer, analyzer, Arc::clone(&shared)).unwrap();

        // the hint is taken by the thread and starts the clock before any tempo is found
        *lock(&shared.bpm_hint) = Some(128.0);
        for block in click_track(48000.0, 128.0, 25.0).chunks(480) {
            while producer.slots() < block.len() {
                thread::sleep(Duration::from_millis(1));
            }
            producer.push_entire_slice(block).unwrap();
        }
        // the callback goes away: the thread analyses what is left, then stops
        drop(producer);
        thread.join().unwrap();

        assert!(lock(&shared.bpm_hint).is_none());
        let bpm = lock(&shared.data).bpm.expect("a tempo");
        assert!((bpm - 128.0).abs() < 0.5, "found {bpm} BPM");
    }
}
