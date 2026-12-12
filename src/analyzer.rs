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

    /// Part of a test track: the tempo goes linearly from `from` to `to` BPM; without drums, only
    /// the noise floor plays.
    #[derive(Clone, Copy, Debug)]
    struct Segment {
        seconds: f32,
        from: f32,
        to: f32,
        drums: bool,
    }

    impl Segment {
        fn steady(bpm: f32, seconds: f32) -> Self {
            Self::ramp(bpm, bpm, seconds)
        }

        fn ramp(from: f32, to: f32, seconds: f32) -> Self {
            Self {
                seconds,
                from,
                to,
                drums: true,
            }
        }

        fn breakdown(bpm: f32, seconds: f32) -> Self {
            Self {
                drums: false,
                ..Self::steady(bpm, seconds)
            }
        }
    }

    /// Tempo at `t` seconds into a track made of `segments` (the first beat at `T0`), the beats
    /// played since the first one (negative before it), and whether the drums play.
    fn tempo_at(segments: &[Segment], t: f32) -> (f32, f32, bool) {
        let mut t = t - T0;
        let mut beats = 0.0;
        for (i, segment) in segments.iter().enumerate() {
            if t < segment.seconds || i == segments.len() - 1 {
                let bpm = segment.from + (segment.to - segment.from) * t / segment.seconds;
                // the tempo is linear: the beats are its mean times the time
                return (bpm, beats + t * (segment.from + bpm) / 120.0, segment.drums);
            }
            beats += segment.seconds * (segment.from + segment.to) / 120.0;
            t -= segment.seconds;
        }
        unreachable!("a track has segments")
    }

    /// What a test track plays, over a noise floor.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Style {
        /// A kick (60 Hz, 50 ms decay) and a noise burst (10 ms) on each beat.
        Clicks,
        /// Clicks, and a softer hat between beats.
        OffbeatHats,
        /// Kick on the beats, snare on 2 and 4, hats on eighths, random ghost hats and syncopated
        /// kicks, random accents, and up to 3 ms of timing jitter.
        Groove,
    }

    impl Style {
        /// The configuration to analyse it with: the groove's hats and snare would hide its kick
        /// from a full-band spectral flux (they make a peak at half the tempo), so only the kick's
        /// band is used.
        fn config(self) -> Config {
            match self {
                Style::Groove => Config::default().with_spectral_flux_frequency_range(20.0, 150.0),
                Style::Clicks | Style::OffbeatHats => Config::default(),
            }
        }
    }

    /// Reproducible random number in `[0, 1)` for an event and a purpose (SplitMix64).
    fn random(event: u64, purpose: u64) -> f32 {
        let mut x = event.wrapping_mul(8).wrapping_add(purpose);
        x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^= x >> 31;
        (x >> 40) as f32 / (1 << 24) as f32
    }

    /// Kick drum `since` seconds after it is hit.
    fn kick(since: f32) -> f32 {
        (std::f32::consts::TAU * 60.0 * since).sin() * (-since / 0.05).exp()
    }

    /// Dance-music kick drum `since` seconds after it is hit: a click, then a sine sweeping from
    /// 150 Hz down to 50 Hz.
    fn dance_kick(since: f32, noise: f32) -> f32 {
        let sweep = 50.0 * since + 100.0 * 0.03 * (1.0 - (-since / 0.03).exp());
        (std::f32::consts::TAU * sweep).sin() * (-since / 0.12).exp()
            + 0.3 * noise * (-since / 0.003).exp()
    }

    /// One sample of a groove, `beats` into it at `period` seconds per beat.
    fn groove(beats: f32, period: f32, noise: f32) -> f32 {
        // one event per sixteenth note, 16 per bar
        let sixteenths = beats * 4.0;
        let event = sixteenths as u64;
        let jitter = 0.006 * (random(event, 0) - 0.5);
        let since = sixteenths.fract() * period / 4.0 - jitter;
        if since < 0.0 {
            return 0.0;
        }
        let hat = noise * (-since / 0.01).exp();
        let mut sample = 0.0;
        // kick on the beats, snare on beats 2 and 4
        if event.is_multiple_of(4) {
            sample += 0.5 * dance_kick(since, noise);
        }
        if event % 8 == 4 {
            sample += 0.3 * noise * (-since / 0.06).exp();
        }
        // hats on eighths, ghost hats on some sixteenths, a kick just before some beats
        if event.is_multiple_of(2) {
            sample += 0.1 * hat;
        } else if random(event, 1) < 0.3 {
            sample += 0.06 * hat;
        }
        if event % 4 == 3 && random(event, 2) < 0.15 {
            sample += 0.25 * dance_kick(since, noise);
        }
        (0.8 + 0.4 * random(event, 3)) * sample
    }

    /// Mono track following `segments`.
    fn tempo_track(sample_rate: f32, segments: &[Segment], style: Style) -> Vec<f32> {
        let seconds = T0 + segments.iter().map(|s| s.seconds).sum::<f32>();
        let mut noise = Noise(0x1234_5678_9abc_def1);
        (0..(sample_rate * seconds) as usize)
            .map(|i| {
                let (bpm, beats, drums) = tempo_at(segments, i as f32 / sample_rate);
                let period = 60.0 / bpm;
                let drums = match style {
                    _ if !drums || beats < 0.0 => 0.0,
                    Style::Groove => groove(beats, period, noise.next()),
                    Style::Clicks | Style::OffbeatHats => {
                        let since_beat = beats.fract() * period;
                        let since_offbeat = (beats - 0.5).rem_euclid(1.0) * period;
                        let hat = noise.next() * (-since_beat / 0.01).exp();
                        let offbeat_hat = if style == Style::OffbeatHats {
                            noise.next() * (-since_offbeat / 0.01).exp()
                        } else {
                            0.0
                        };
                        0.5 * kick(since_beat) + 0.3 * hat + 0.15 * offbeat_hat
                    }
                };
                drums + 0.01 * noise.next()
            })
            .collect()
    }

    /// Click track at a steady tempo, `seconds` long.
    pub(crate) fn click_track(sample_rate: f32, bpm: f32, seconds: f32) -> Vec<f32> {
        tempo_track(
            sample_rate,
            &[Segment::steady(bpm, seconds - T0)],
            Style::Clicks,
        )
    }

    /// Readings after each block of 512 samples, with the time of the block's end.
    fn analyse(sample_rate: u32, config: &Config, samples: &[f32]) -> Vec<(f32, Data)> {
        let mut analyzer = Analyzer::new(sample_rate, config);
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
    fn check_steady(sample_rate: u32, bpm: f32, style: Style) {
        let seconds = 30.0;
        let track = tempo_track(
            sample_rate as f32,
            &[Segment::steady(bpm, seconds - T0)],
            style,
        );
        let readings = analyse(sample_rate, &style.config(), &track);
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
            "{sample_rate} Hz, {bpm} BPM, {style:?}: found {found:.2} BPM, phase error mean \
             {mean_error:.3}, max {max_error:.3} beat"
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

    /// How far from the music a reading may be and still follow it: BPM, and phase in beats.
    const FOLLOW_TOLERANCE: (f32, f32) = (0.5, 0.05);

    /// For each segment after the first, the seconds from its start until the readings follow the
    /// music to its end, within `tolerance`; `None` if they never do.
    fn reaction_times(
        sample_rate: u32,
        segments: &[Segment],
        style: Style,
        tolerance: (f32, f32),
    ) -> Vec<Option<f32>> {
        let track = tempo_track(sample_rate as f32, segments, style);
        let readings = analyse(sample_rate, &style.config(), &track);
        let follows = |t: f32, data: &Data| {
            let (bpm, beats, _) = tempo_at(segments, t);
            let phase_error =
                ((data.phase - beats.rem_euclid(1.0) + 0.5).rem_euclid(1.0) - 0.5).abs();
            data.bpm
                .is_some_and(|found| (found - bpm).abs() < tolerance.0)
                && phase_error < tolerance.1
        };

        let mut times = Vec::new();
        let mut start = T0 + segments[0].seconds;
        for segment in &segments[1..] {
            let end = start + segment.seconds;
            // the time of the first reading after the last one that does not follow
            let mut since = Some(start);
            for (t, data) in readings.iter().filter(|(t, _)| *t > start && *t <= end) {
                if !follows(*t, data) {
                    since = None;
                } else if since.is_none() {
                    since = Some(*t);
                }
            }
            times.push(since.map(|t| t - start));
            start = end;
        }
        times
    }

    /// Prints how fast the tracker follows each change of `segments`, within `FOLLOW_TOLERANCE`,
    /// then checks it is within `limits` seconds.
    fn check_reactions(
        name: &str,
        sample_rate: u32,
        style: Style,
        segments: &[Segment],
        limits: &[f32],
    ) {
        check_reactions_within(name, sample_rate, style, segments, limits, FOLLOW_TOLERANCE);
    }

    /// [`check_reactions`] within `tolerance`.
    fn check_reactions_within(
        name: &str,
        sample_rate: u32,
        style: Style,
        segments: &[Segment],
        limits: &[f32],
        tolerance: (f32, f32),
    ) {
        let times = reaction_times(sample_rate, segments, style, tolerance);
        let shown: Vec<_> = times
            .iter()
            .map(|time| time.map_or("never".to_string(), |t| format!("{t:.1} s")))
            .collect();
        println!("{name}, {sample_rate} Hz, {style:?}: {}", shown.join(", "));
        for (time, limit) in times.iter().zip(limits) {
            assert!(
                time.is_some_and(|t| t <= *limit),
                "{name}, {sample_rate} Hz, {style:?}: follows after {shown:?}, limits {limits:?}"
            );
        }
    }

    #[test]
    fn small_tempo_step() {
        let segments = [Segment::steady(128.0, 20.0), Segment::steady(132.0, 20.0)];
        check_reactions("128 -> 132 BPM", 44100, Style::Clicks, &segments, &[3.0]);
    }

    #[test]
    fn tempo_steps() {
        let segments = [
            Segment::steady(128.0, 20.0),
            Segment::steady(140.0, 20.0),
            Segment::steady(126.0, 20.0),
        ];
        check_reactions(
            "128 -> 140 -> 126 BPM",
            44100,
            Style::Clicks,
            &segments,
            &[4.0, 4.0],
        );
    }

    #[test]
    fn tempo_step_48000() {
        let segments = [Segment::steady(128.0, 20.0), Segment::steady(140.0, 20.0)];
        check_reactions("128 -> 140 BPM", 48000, Style::Clicks, &segments, &[4.0]);
    }

    #[test]
    fn tempo_jumps() {
        let segments = [
            Segment::steady(128.0, 20.0),
            Segment::steady(174.0, 20.0),
            Segment::steady(100.0, 20.0),
        ];
        check_reactions(
            "128 -> 174 -> 100 BPM",
            44100,
            Style::Clicks,
            &segments,
            &[5.0, 5.0],
        );
    }

    #[test]
    fn tempo_ramp() {
        let segments = [
            Segment::steady(124.0, 20.0),
            Segment::ramp(124.0, 130.0, 16.0),
            Segment::steady(130.0, 10.0),
        ];
        // the tempo is measured over the latest beats, about 2 s behind: 0.75 BPM on this ramp
        check_reactions_within(
            "124 -> 130 BPM in 16 s",
            44100,
            Style::Clicks,
            &segments,
            &[3.0, 1.0],
            (1.0, FOLLOW_TOLERANCE.1),
        );
    }

    #[test]
    fn breakdown() {
        let segments = [
            Segment::steady(128.0, 20.0),
            Segment::breakdown(128.0, 8.0),
            Segment::steady(128.0, 15.0),
        ];
        check_reactions(
            "128 BPM, 8 s breakdown",
            44100,
            Style::Clicks,
            &segments,
            &[0.0, 2.0],
        );
    }

    #[test]
    fn click_tracks_44100() {
        for bpm in [90.0, 120.0, 128.0, 140.0, 174.0] {
            check_steady(44100, bpm, Style::Clicks);
        }
    }

    #[test]
    fn click_tracks_48000() {
        for bpm in [90.0, 120.0, 128.0, 140.0, 174.0] {
            check_steady(48000, bpm, Style::Clicks);
        }
    }

    #[test]
    fn click_tracks_with_offbeat_hats() {
        for bpm in [124.0, 128.0, 135.0] {
            check_steady(44100, bpm, Style::OffbeatHats);
        }
    }

    #[test]
    fn grooves() {
        for bpm in [90.0, 128.0, 174.0] {
            check_steady(44100, bpm, Style::Groove);
        }
    }

    #[test]
    fn groove_tempo_changes() {
        let segments = [
            Segment::steady(128.0, 20.0),
            Segment::steady(140.0, 20.0),
            Segment::steady(174.0, 20.0),
        ];
        check_reactions(
            "128 -> 140 -> 174 BPM",
            44100,
            Style::Groove,
            &segments,
            &[4.0, 5.0],
        );
    }

    #[test]
    fn stereo_i16_input() {
        let mono = click_track(48000.0, 128.0, 25.0);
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
        let readings = analyse(44100, &Config::default(), &silence);
        assert_eq!(readings.last().unwrap().1, Data::default());

        let mut noise = Noise(42);
        let noise: Vec<f32> = (0..44100 * 20).map(|_| noise.next()).collect();
        for (_, data) in analyse(44100, &Config::default(), &noise) {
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
