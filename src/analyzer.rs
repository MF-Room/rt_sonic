use std::mem;
use std::ops::Range;
use std::sync::Arc;

use circular_buffer::FixedCircularBuffer;
use realfft::{RealFftPlanner, RealToComplex, num_complex::Complex32};

use crate::beat_tracker::BeatTracker;
use crate::config::Config;
use crate::data::Data;
use crate::{FFT_SIZE, HOP_SIZE};

/// The published spectral flux is divided by this.
const SPECTRAL_FLUX_SCALE: f32 = 10.0;

/// Turns mono audio into spectral flux, one value per hop, and feeds it to the beat tracker.
///
/// Independent of the audio backend: [`crate::audio`] feeds it from the device, the tests from
/// synthetic signals. It allocates nothing after [`Analyzer::new`].
pub(crate) struct Analyzer {
    sample_rate: f32,
    /// Last `FFT_SIZE` samples.
    samples: Box<FixedCircularBuffer<f32, FFT_SIZE>>,
    /// Samples received since the last hop.
    new_samples: usize,
    /// Hann window.
    window: Vec<f32>,
    fft: Arc<dyn RealToComplex<f32>>,
    frame: Vec<f32>,
    spectrum: Vec<Complex32>,
    scratch: Vec<Complex32>,
    /// FFT bins in the spectral flux frequency range.
    bins: Range<usize>,
    /// Magnitudes of `bins` in the previous frame.
    magnitudes: Vec<f32>,
    /// Whether `magnitudes` holds a frame yet.
    primed: bool,
    spectral_flux: f32,
    tracker: BeatTracker,
}

impl Analyzer {
    /// Creates an analyzer for audio sampled at `sample_rate` Hz.
    pub(crate) fn new(sample_rate: u32, config: &Config) -> Self {
        let sample_rate = sample_rate as f32;
        let fft = RealFftPlanner::<f32>::new().plan_fft_forward(FFT_SIZE);
        let window = (0..FFT_SIZE)
            .map(|i| 0.5 * (1.0 - (std::f32::consts::TAU * i as f32 / (FFT_SIZE - 1) as f32).cos()))
            .collect();

        // bin k holds frequency k * sample_rate / FFT_SIZE; bin 0 (DC offset) is never used
        let (min_freq, max_freq) = config.get_spectral_flux_frequency_range();
        let bin_freq = sample_rate / FFT_SIZE as f32;
        let nyquist_bin = FFT_SIZE / 2;
        let first = (1..=nyquist_bin)
            .find(|&k| k as f32 * bin_freq > min_freq)
            .unwrap_or(nyquist_bin + 1);
        let end = (first..=nyquist_bin)
            .find(|&k| k as f32 * bin_freq > max_freq)
            .unwrap_or(nyquist_bin + 1);

        Self {
            sample_rate,
            samples: FixedCircularBuffer::boxed(),
            new_samples: 0,
            window,
            frame: fft.make_input_vec(),
            spectrum: fft.make_output_vec(),
            scratch: fft.make_scratch_vec(),
            fft,
            bins: first..end,
            magnitudes: vec![0.0; end - first],
            primed: false,
            spectral_flux: 0.0,
            tracker: BeatTracker::new(HOP_SIZE as f32 / sample_rate, config),
        }
    }

    /// Analyses mono samples: one step per `HOP_SIZE` samples, once `FFT_SIZE` samples arrived.
    pub(crate) fn process(&mut self, samples: impl IntoIterator<Item = f32>) {
        for sample in samples {
            self.samples.push_back(sample);
            self.new_samples += 1;
            if self.new_samples >= HOP_SIZE && self.samples.is_full() {
                self.hop();
            }
        }
    }

    /// Sets the tempo of the beat clock.
    pub(crate) fn set_bpm(&mut self, bpm: f32) {
        self.tracker.set_bpm(bpm);
    }

    /// Current reading.
    pub(crate) fn data(&self) -> Data {
        let clock = self.tracker.clock();
        Data {
            spectral_flux: self.spectral_flux / SPECTRAL_FLUX_SCALE,
            bpm: clock.map(|c| c.bpm()),
            phase: clock.map_or(0.0, |c| c.phase()),
            onset_count: clock.map_or(0, |c| c.beats()),
            // counted by the audio stream, see `AudioAnalysis::snapshot`
            dropouts: 0,
        }
    }

    fn hop(&mut self) {
        let dt = self.new_samples as f32 / self.sample_rate;
        self.new_samples = 0;

        let (older, newer) = self.samples.as_slices();
        for ((x, &sample), &w) in self
            .frame
            .iter_mut()
            .zip(older.iter().chain(newer))
            .zip(&self.window)
        {
            *x = sample * w;
        }
        self.fft
            .process_with_scratch(&mut self.frame, &mut self.spectrum, &mut self.scratch)
            .expect("buffers made by the FFT plan");

        // spectral flux: how much the magnitude of each bin grew since the previous frame
        let mut flux = 0.0;
        for (previous, bin) in self
            .magnitudes
            .iter_mut()
            .zip(&self.spectrum[self.bins.clone()])
        {
            let magnitude = bin.norm();
            flux += (magnitude - *previous).max(0.0);
            *previous = magnitude;
        }
        // a broken device can send NaN or infinity: count it as silence
        if !flux.is_finite() {
            flux = 0.0;
        }

        // the first frame has nothing to compare to: its flux would be a huge fake onset
        if mem::replace(&mut self.primed, true) {
            self.spectral_flux = flux;
            self.tracker.push(flux, dt);
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::audio::downmix;

    /// Xorshift noise in `[-1, 1)`, reproducible.
    struct Noise(u64);

    impl Noise {
        fn next(&mut self) -> f32 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 40) as f32 / (1 << 23) as f32 - 1.0
        }
    }

    /// First click of the click tracks, in seconds.
    const T0: f32 = 0.1;

    /// Mono click track: a kick (60 Hz, 50 ms decay) and a noise burst (10 ms) on each beat, an
    /// optional softer hat between beats, over a noise floor.
    pub(crate) fn click_track(
        sample_rate: f32,
        bpm: f32,
        seconds: f32,
        offbeat_hats: bool,
    ) -> Vec<f32> {
        let period = 60.0 / bpm;
        let mut noise = Noise(0x1234_5678_9abc_def1);
        (0..(sample_rate * seconds) as usize)
            .map(|i| {
                let t = i as f32 / sample_rate - T0;
                let since_beat = if t < 0.0 { f32::INFINITY } else { t % period };
                let since_offbeat = (t - period / 2.0).rem_euclid(period);
                let kick =
                    (std::f32::consts::TAU * 60.0 * since_beat).sin() * (-since_beat / 0.05).exp();
                let hat = noise.next() * (-since_beat / 0.01).exp();
                let offbeat_hat = if offbeat_hats && t > 0.0 {
                    noise.next() * (-since_offbeat / 0.01).exp()
                } else {
                    0.0
                };
                0.5 * kick + 0.3 * hat + 0.15 * offbeat_hat + 0.01 * noise.next()
            })
            .collect()
    }

    /// Readings after each block of 512 samples, with the time of the block's end.
    fn analyse(sample_rate: u32, samples: &[f32]) -> Vec<(f32, Data)> {
        let mut analyzer = Analyzer::new(sample_rate, &Config::default());
        samples
            .chunks(512)
            .enumerate()
            .map(|(i, block)| {
                analyzer.process(block.iter().copied());
                let end = (i * 512 + block.len()) as f32 / sample_rate as f32;
                (end, analyzer.data())
            })
            .collect()
    }

    /// Checks tempo, phase and beat count over the last 10 s of a click track.
    fn check_click_track(sample_rate: u32, bpm: f32, offbeat_hats: bool) {
        let seconds = 30.0;
        let track = click_track(sample_rate as f32, bpm, seconds, offbeat_hats);
        let readings = analyse(sample_rate, &track);
        let last_10_s: Vec<_> = readings
            .iter()
            .filter(|(t, _)| *t > seconds - 10.0)
            .collect();

        let found = last_10_s.last().unwrap().1.bpm.expect("a tempo");
        assert!(
            (found - bpm).abs() < 0.5,
            "{sample_rate} Hz, {bpm} BPM: found {found} BPM"
        );

        let phase_errors: Vec<f32> = last_10_s
            .iter()
            .map(|(t, data)| {
                let expected = ((t - T0) * bpm / 60.0).rem_euclid(1.0);
                ((data.phase - expected + 0.5).rem_euclid(1.0) - 0.5).abs()
            })
            .collect();
        let mean_error = phase_errors.iter().sum::<f32>() / phase_errors.len() as f32;
        let max_error = phase_errors.iter().copied().fold(0.0, f32::max);
        assert!(
            mean_error < 0.03 && max_error < 0.06,
            "{sample_rate} Hz, {bpm} BPM: phase error mean {mean_error}, max {max_error}"
        );

        println!(
            "{sample_rate} Hz, {bpm} BPM{}: found {found:.2} BPM, phase error mean {mean_error:.3}, \
             max {max_error:.3} beat",
            if offbeat_hats {
                " with offbeat hats"
            } else {
                ""
            }
        );

        for pair in last_10_s.windows(2) {
            let step = pair[1].1.onset_count - pair[0].1.onset_count;
            assert!(step <= 1, "{bpm} BPM: {step} beats in one block");
        }
        let counted = last_10_s.last().unwrap().1.onset_count - last_10_s[0].1.onset_count;
        let expected = (last_10_s.last().unwrap().0 - last_10_s[0].0) * bpm / 60.0;
        assert!(
            (counted as f32 - expected).abs() <= 1.0,
            "{bpm} BPM: {counted} beats counted, {expected} expected"
        );
    }

    #[test]
    fn click_tracks_44100() {
        for bpm in [90.0, 120.0, 128.0, 140.0, 174.0] {
            check_click_track(44100, bpm, false);
        }
    }

    #[test]
    fn click_tracks_48000() {
        for bpm in [90.0, 120.0, 128.0, 140.0, 174.0] {
            check_click_track(48000, bpm, false);
        }
    }

    #[test]
    fn click_tracks_with_offbeat_hats() {
        for bpm in [124.0, 128.0, 135.0] {
            check_click_track(44100, bpm, true);
        }
    }

    #[test]
    fn stereo_i16_input() {
        let mono = click_track(48000.0, 128.0, 25.0, false);
        let stereo: Vec<i16> = mono
            .iter()
            .flat_map(|&s| {
                let s = (s * i16::MAX as f32) as i16;
                [s, s]
            })
            .collect();
        let mut analyzer = Analyzer::new(48000, &Config::default());
        for block in stereo.chunks(1024) {
            analyzer.process(downmix(block, 2));
        }
        let bpm = analyzer.data().bpm.expect("a tempo");
        assert!((bpm - 128.0).abs() < 0.5, "found {bpm} BPM");
    }

    #[test]
    fn silence_and_noise_do_not_break_it() {
        let silence = vec![0.0; 44100 * 20];
        let readings = analyse(44100, &silence);
        assert_eq!(readings.last().unwrap().1, Data::default());

        let mut noise = Noise(42);
        let noise: Vec<f32> = (0..44100 * 20).map(|_| noise.next()).collect();
        for (_, data) in analyse(44100, &noise) {
            assert!(data.spectral_flux.is_finite() && data.phase.is_finite());
            assert!((0.0..1.0).contains(&data.phase));
            assert!(data.bpm.is_none_or(|bpm| bpm.is_finite()));
        }
    }

    #[test]
    fn bpm_hint_starts_the_clock() {
        let mut analyzer = Analyzer::new(44100, &Config::default());
        analyzer.set_bpm(128.0);
        assert_eq!(analyzer.data().bpm, Some(128.0));
        // half a second of silence: the clock runs at the given tempo
        analyzer.process(std::iter::repeat_n(0.0, 22050));
        let data = analyzer.data();
        assert_eq!(data.bpm, Some(128.0));
        assert_eq!(data.onset_count, 1);
    }
}
