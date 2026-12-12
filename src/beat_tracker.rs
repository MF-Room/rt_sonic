use std::iter::successors;
use std::ops::RangeInclusive;
use std::sync::Arc;

use circular_buffer::FixedCircularBuffer;
use realfft::{ComplexToReal, RealFftPlanner, RealToComplex, num_complex::Complex32};

use crate::config::Config;
use crate::{FFT_SIZE, HOP_SIZE, NOVELTY_SAMPLES};

/// Weight of the tempo penalty in the beat-tracking dynamic program.
const SCORE_FACTOR: f32 = 10.0;
/// Size of the zero-padded autocorrelation FFT: at least twice `NOVELTY_SAMPLES`, so that the
/// autocorrelation does not wrap around.
const ACF_SIZE: usize = 4096;
/// Tempo candidates kept from the autocorrelation peaks.
const CANDIDATES: usize = 3;
/// Binomial kernel the autocorrelation is smoothed with before its peaks are searched.
const SMOOTHING: [f32; 5] = [1.0 / 16.0, 4.0 / 16.0, 6.0 / 16.0, 4.0 / 16.0, 1.0 / 16.0];
/// Tempos closer than this (relative) are the same tempo moving: the clock follows them.
const BPM_TOLERANCE: f32 = 0.1;
/// A tempo candidate takes over from the followed one once its peak is this many times higher...
const SWITCH_RATIO: f32 = 1.25;
/// ...for this long, in seconds.
const SWITCH_TIME: f32 = 1.0;
/// Most recent tracked beats from which the tempo and phase are measured: fewer react faster to a
/// tempo change, more jitter less.
const RECENT_BEATS: usize = 6;
/// Share of the tempo error the clock corrects at each hop.
const K_BPM: f32 = 0.01;
/// Share of the phase error the clock corrects at each hop.
const K_PHASE: f32 = 0.02;
/// Delay, in hops, between an onset and the peak of its spectral flux: the flux of a new sound
/// grows fastest when the sound fills half of the FFT frame.
const ONSET_DELAY: f32 = FFT_SIZE as f32 / 2.0 / HOP_SIZE as f32;

/// Beat clock: runs at its tempo between measurements, which steer it smoothly.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Clock {
    bpm: f32,
    /// Position within the current beat, in `[0, 1)`.
    phase: f32,
    beats: u64,
    /// Phase correction, in beats, applied during the next `advance`.
    correction: f32,
}

impl Clock {
    fn new(bpm: f32, phase: f32) -> Self {
        Self {
            bpm,
            phase,
            beats: 0,
            correction: 0.0,
        }
    }

    /// Tempo, in BPM.
    pub(crate) fn bpm(&self) -> f32 {
        self.bpm
    }

    /// Position within the current beat, in `[0, 1)`: 0 is on the beat.
    pub(crate) fn phase(&self) -> f32 {
        self.phase
    }

    /// Beats counted since the clock started.
    pub(crate) fn beats(&self) -> u64 {
        self.beats
    }

    /// Moves the clock `dt` seconds forward, with the pending phase correction. The correction is
    /// limited so that the clock never goes back nor more than doubles its speed: every beat is
    /// counted once.
    fn advance(&mut self, dt: f32) {
        let step = dt * self.bpm / 60.0;
        let correction = self.correction.clamp(-step / 2.0, step);
        self.correction = 0.0;
        let position = self.phase + step + correction;
        self.beats += position as u64;
        self.phase = position.fract();
    }

    /// Steers the clock toward a measured tempo and phase.
    fn steer(&mut self, bpm: f32, phase: f32) {
        self.bpm += K_BPM * (bpm - self.bpm);
        self.correction = K_PHASE * ((phase - self.phase + 0.5).rem_euclid(1.0) - 0.5);
    }
}

/// Finds the tempo and the beats in the spectral flux (the novelty curve), and runs the beat clock.
///
/// It allocates nothing after [`BeatTracker::new`].
pub(crate) struct BeatTracker {
    /// Duration of a hop, in seconds.
    hop_duration: f32,
    min_bpm: f32,
    max_bpm: f32,
    /// Autocorrelation lags of the tempo range, in hops.
    lags: RangeInclusive<usize>,
    novelty: Box<FixedCircularBuffer<f32, NOVELTY_SAMPLES>>,
    acf_fft: Arc<dyn RealToComplex<f32>>,
    acf_ifft: Arc<dyn ComplexToReal<f32>>,
    acf_input: Vec<f32>,
    acf_spectrum: Vec<Complex32>,
    acf: Vec<f32>,
    acf_scratch: Vec<Complex32>,
    /// Normalized novelty for the dynamic program.
    normalized: Vec<f32>,
    penalty: Vec<f32>,
    scores: Vec<f32>,
    previous: Vec<Option<usize>>,
    /// Tempo stronger than the followed one, and for how long it has been, in seconds.
    challenger: Option<(f32, f32)>,
    clock: Option<Clock>,
}

/// A tempo found in the autocorrelation, with the height of its peak.
#[derive(Clone, Copy, Debug, Default)]
struct Candidate {
    bpm: f32,
    strength: f32,
}

/// Whether two tempos (or periods) are the same one moving, within `BPM_TOLERANCE`.
fn same_tempo(a: f32, b: f32) -> bool {
    (a / b - 1.0).abs() < BPM_TOLERANCE
}

/// Whether the strongest candidate challenges the one the clock follows (if any): its peak is
/// `SWITCH_RATIO` times higher, and it is not at double or half the clock's tempo (hats or kicks
/// alone would make the clock flip between them).
fn challenges(strongest: Candidate, followed: Option<Candidate>, clock_bpm: f32) -> bool {
    let octave =
        same_tempo(strongest.bpm, 2.0 * clock_bpm) || same_tempo(strongest.bpm, 0.5 * clock_bpm);
    !octave && followed.is_none_or(|followed| strongest.strength > SWITCH_RATIO * followed.strength)
}

impl BeatTracker {
    /// Creates a tracker for novelty values `hop_duration` seconds apart.
    pub(crate) fn new(hop_duration: f32, config: &Config) -> Self {
        let (min_bpm, max_bpm) = config.get_bpm_range();
        let lag = |bpm: f32| 60.0 / (bpm * hop_duration);
        // a peak is compared to its smoothed neighbours, `SMOOTHING` reaches 2 lags further; long
        // lags overlap too little to be measured
        let lags = (lag(max_bpm).floor() as usize).max(3)
            ..=(lag(min_bpm).ceil() as usize).min(NOVELTY_SAMPLES / 2);

        let mut planner = RealFftPlanner::<f32>::new();
        let acf_fft = planner.plan_fft_forward(ACF_SIZE);
        let acf_ifft = planner.plan_fft_inverse(ACF_SIZE);
        let scratch_len = acf_fft.get_scratch_len().max(acf_ifft.get_scratch_len());

        Self {
            hop_duration,
            min_bpm,
            max_bpm,
            lags,
            novelty: FixedCircularBuffer::boxed(),
            acf_input: acf_fft.make_input_vec(),
            acf_spectrum: acf_fft.make_output_vec(),
            acf: acf_ifft.make_output_vec(),
            acf_scratch: vec![Complex32::default(); scratch_len],
            acf_fft,
            acf_ifft,
            normalized: vec![0.0; NOVELTY_SAMPLES],
            penalty: Vec::with_capacity(2 * NOVELTY_SAMPLES),
            scores: vec![0.0; NOVELTY_SAMPLES],
            previous: vec![None; NOVELTY_SAMPLES],
            challenger: None,
            clock: None,
        }
    }

    /// The beat clock, once a tempo was found or given.
    pub(crate) fn clock(&self) -> Option<&Clock> {
        self.clock.as_ref()
    }

    /// Sets the tempo of the beat clock, starting it if needed.
    pub(crate) fn set_bpm(&mut self, bpm: f32) {
        self.challenger = None;
        match &mut self.clock {
            Some(clock) => clock.bpm = bpm,
            None => self.clock = Some(Clock::new(bpm, 0.0)),
        }
    }

    /// Adds the novelty of a hop `dt` seconds after the previous one, and steers the clock once
    /// the window is full.
    pub(crate) fn push(&mut self, novelty: f32, dt: f32) {
        if let Some(clock) = &mut self.clock {
            clock.advance(dt);
        }
        self.novelty.push_back(novelty);
        if !self.novelty.is_full() {
            return;
        }

        let Some(window_bpm) = self.choose_tempo(dt) else {
            return;
        };
        let period = 60.0 / (window_bpm * self.hop_duration);
        let Some((bpm, phase)) = self.measure_beats(period) else {
            return;
        };
        match &mut self.clock {
            Some(clock) => clock.steer(bpm, phase),
            None => self.clock = Some(Clock::new(bpm, phase)),
        }
    }

    /// Tempo of the window, `dt` seconds after the previous call: the strongest candidate at
    /// first, then the one the clock follows (within `BPM_TOLERANCE` of its tempo). A candidate
    /// that [`challenges`] it for `SWITCH_TIME` takes over, and the clock jumps to its tempo.
    fn choose_tempo(&mut self, dt: f32) -> Option<f32> {
        let candidates = self.tempo_candidates();
        let strongest = candidates.clone().next()?;
        let Some(clock) = &mut self.clock else {
            return Some(strongest.bpm);
        };

        let distance = |c: &Candidate| (c.bpm - clock.bpm).abs();
        let followed = candidates
            .filter(|c| same_tempo(c.bpm, clock.bpm))
            .min_by(|a, b| distance(a).total_cmp(&distance(b)));
        if !challenges(strongest, followed, clock.bpm) {
            self.challenger = None;
            return followed.map(|c| c.bpm);
        }

        let held = match self.challenger {
            Some((bpm, held)) if same_tempo(bpm, strongest.bpm) => held + dt,
            _ => dt,
        };
        if held < SWITCH_TIME {
            self.challenger = Some((strongest.bpm, held));
            return followed.map(|c| c.bpm);
        }
        self.challenger = None;
        clock.bpm = strongest.bpm;
        Some(strongest.bpm)
    }

    /// The highest autocorrelation peaks of the novelty in the tempo range, strongest first; none
    /// in silence. Recent hops weigh more, so that a new tempo shows before it fills the window.
    fn tempo_candidates(&mut self) -> impl Iterator<Item = Candidate> + Clone + use<> {
        let n = self.novelty.len();
        let mean = self.novelty.iter().sum::<f32>() / n as f32;
        for (i, (x, &v)) in self
            .acf_input
            .iter_mut()
            .zip(self.novelty.iter())
            .enumerate()
        {
            // from 0 for the oldest hop to 1 for the newest: in the autocorrelation, which
            // multiplies two hops, the newest eighth of the window weighs as much as the rest
            let weight = ((i + 1) as f32 / n as f32).powi(2);
            *x = (v - mean) * weight;
        }
        // the FFT uses its input as scratch space: the zero padding is rewritten every time
        self.acf_input[n..].fill(0.0);

        // autocorrelation = inverse FFT of the power spectrum
        self.acf_fft
            .process_with_scratch(
                &mut self.acf_input,
                &mut self.acf_spectrum,
                &mut self.acf_scratch,
            )
            .expect("buffers made by the FFT plan");
        for bin in &mut self.acf_spectrum {
            *bin = Complex32::new(bin.norm_sqr(), 0.0);
        }
        self.acf_ifft
            .process_with_scratch(&mut self.acf_spectrum, &mut self.acf, &mut self.acf_scratch)
            .expect("buffers made by the FFT plan");

        // onsets make peaks 1 or 2 lags wide: sampled between two lags, a peak looks much lower
        // than at its double lag, which then wins (half tempo); smoothing widens them
        let acf = &self.acf;
        let smoothed = |lag: usize| -> f32 {
            SMOOTHING
                .iter()
                .enumerate()
                .map(|(k, w)| w * acf[lag + k - SMOOTHING.len() / 2])
                .sum()
        };

        // strongest first; a strength of 0 marks an empty slot
        let mut best = [Candidate::default(); CANDIDATES];
        for lag in self.lags.clone() {
            let (left, peak, right) = (smoothed(lag - 1), smoothed(lag), smoothed(lag + 1));
            if !(peak > left && peak > right && peak > 0.0) {
                continue;
            }
            // top of the parabola through the three points, within half a lag of `lag`
            let offset = 0.5 * (left - right) / (left - 2.0 * peak + right);
            let strength = peak - 0.25 * (left - right) * offset;
            let bpm = 60.0 / ((lag as f32 + offset) * self.hop_duration);
            if bpm > self.min_bpm && bpm < self.max_bpm && strength > best[CANDIDATES - 1].strength
            {
                best[CANDIDATES - 1] = Candidate { bpm, strength };
                best.sort_unstable_by(|a, b| b.strength.total_cmp(&a.strength));
            }
        }
        best.into_iter().filter(|c| c.strength > 0.0)
    }

    /// Tempo and phase now (at the end of the window) of the latest beats, tracked at about
    /// `period` hops per beat; `None` in silence, or if they are not about `period` apart.
    fn measure_beats(&mut self, period: f32) -> Option<(f32, f32)> {
        let max = self.novelty.iter().copied().fold(0.0, f32::max);
        if max <= 0.0 {
            return None;
        }
        for (x, &v) in self.normalized.iter_mut().zip(self.novelty.iter()) {
            *x = v / max;
        }
        let last = track_beats(
            &self.normalized,
            period,
            SCORE_FACTOR,
            &mut self.penalty,
            &mut self.scores,
            &mut self.previous,
        );
        let latest = successors(Some(last), |&beat| self.previous[beat]).take(RECENT_BEATS);
        let (beat_period, last_beat) = fit_beats(latest.map(|beat| beat as f32))
            .filter(|&(fitted, _)| same_tempo(fitted, period))?;

        let now = (NOVELTY_SAMPLES - 1) as f32 + ONSET_DELAY;
        let phase = ((now - last_beat) / beat_period).rem_euclid(1.0);
        // rem_euclid rounds a tiny negative value up to 1.0
        let phase = if phase < 1.0 { phase } else { 0.0 };
        Some((60.0 / (beat_period * self.hop_duration), phase))
    }
}

/// Least-squares line through beat positions given latest first, one beat apart: the period, and
/// the fitted position of the latest beat. `None` for fewer than 3 beats.
fn fit_beats(latest_first: impl Iterator<Item = f32>) -> Option<(f32, f32)> {
    // position = last - period * k, k beats back
    let (mut n, mut sum_k, mut sum_k2, mut sum_b, mut sum_kb) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for (k, b) in latest_first.enumerate() {
        let k = k as f32;
        n += 1.0;
        sum_k += k;
        sum_k2 += k * k;
        sum_b += b;
        sum_kb += k * b;
    }
    if n < 3.0 {
        return None;
    }
    let period = -(n * sum_kb - sum_k * sum_b) / (n * sum_k2 - sum_k * sum_k);
    let last = (sum_b + period * sum_k) / n;
    Some((period, last))
}

/// Beat tracking by dynamic programming (Müller, FMP C6S3) in `novelty`, for beats about `period`
/// samples apart. Returns the last beat of the best sequence; `previous[beat]` is the beat before.
///
/// `scores[i]` is the best score of a beat sequence ending at `i`: the novelty at its beats minus,
/// for each gap, `factor * log2(gap / period)²`. Only gaps from `period / 2` to `2 * period` are
/// tried: other gaps cost more than `factor` and lose to a sequence with a beat in between (the
/// test `restricted_search_matches_full_search` checks it). `penalty` is a work buffer.
fn track_beats(
    novelty: &[f32],
    period: f32,
    factor: f32,
    penalty: &mut Vec<f32>,
    scores: &mut [f32],
    previous: &mut [Option<usize>],
) -> usize {
    let min_gap = ((period / 2.0) as usize).max(1);
    let max_gap = ((period * 2.0).ceil() as usize).max(min_gap);
    // penalty[k] is for a gap of `max_gap - k`: in the order of the candidate beats below
    penalty.clear();
    penalty.extend(
        (min_gap..=max_gap)
            .rev()
            .map(|gap| -factor * (gap as f32 / period).log2().powi(2)),
    );

    for i in 0..novelty.len() {
        let mut best = None;
        if i >= min_gap {
            let first = i.saturating_sub(max_gap);
            let (k, score) = last_max_sum(
                &scores[first..=i - min_gap],
                &penalty[max_gap - (i - first)..],
            );
            best = Some((first + k, score));
        }
        (scores[i], previous[i]) = match best {
            Some((j, score)) if score > 0.0 => (novelty[i] + score, Some(j)),
            // no worthwhile beat before: a sequence starts here
            _ => (novelty[i], None),
        };
    }

    (0..novelty.len())
        .reduce(|best, i| if scores[i] >= scores[best] { i } else { best })
        .expect("novelty is not empty")
}

/// Position and value of the largest `a[k] + b[k]`, the last one on a tie (the latest beat).
///
/// The inner loop of the beat tracking: the maximum is taken over independent lanes, which the
/// compiler vectorizes, then searched for from the end.
fn last_max_sum(a: &[f32], b: &[f32]) -> (usize, f32) {
    const LANES: usize = 8;
    let (a_chunks, a_rest) = a.as_chunks::<LANES>();
    let (b_chunks, b_rest) = b[..a.len()].as_chunks::<LANES>();
    let mut lanes = [f32::NEG_INFINITY; LANES];
    for (a, b) in a_chunks.iter().zip(b_chunks) {
        for lane in 0..LANES {
            let sum = a[lane] + b[lane];
            if sum > lanes[lane] {
                lanes[lane] = sum;
            }
        }
    }
    let max = a_rest
        .iter()
        .zip(b_rest)
        .map(|(a, b)| a + b)
        .chain(lanes)
        .fold(f32::NEG_INFINITY, f32::max);
    let position = a
        .iter()
        .zip(b)
        .rposition(|(a, b)| a + b == max)
        .expect("the maximum is one of the sums");
    (position, max)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Beat sequence of `track_beats`, first beat first.
    fn beats(novelty: &[f32], period: f32, factor: f32) -> Vec<usize> {
        let n = novelty.len();
        let (mut penalty, mut scores, mut previous) = (Vec::new(), vec![0.0; n], vec![None; n]);
        let last = track_beats(
            novelty,
            period,
            factor,
            &mut penalty,
            &mut scores,
            &mut previous,
        );
        let mut beats: Vec<_> = successors(Some(last), |&b| previous[b]).collect();
        beats.reverse();
        beats
    }

    /// The same dynamic program, trying every gap.
    fn beats_full_search(novelty: &[f32], period: f32, factor: f32) -> Vec<usize> {
        let n = novelty.len();
        let mut scores = vec![0.0f32; n];
        let mut previous = vec![None; n];
        scores[0] = novelty[0];
        for i in 1..n {
            let (j, score) = (0..i)
                .map(|j| {
                    let gap = (i - j) as f32;
                    (j, scores[j] - factor * (gap / period).log2().powi(2))
                })
                .max_by(|a, b| a.1.total_cmp(&b.1))
                .unwrap();
            (scores[i], previous[i]) = if score > 0.0 {
                (novelty[i] + score, Some(j))
            } else {
                (novelty[i], None)
            };
        }
        let mut beat = (0..n)
            .max_by(|&a, &b| scores[a].total_cmp(&scores[b]))
            .unwrap();
        let mut beats = vec![beat];
        while let Some(b) = previous[beat] {
            beat = b;
            beats.push(beat);
        }
        beats.reverse();
        beats
    }

    #[test]
    fn simple_beat_tracking() {
        let novelty = [0.1, 0.0, 1.0, 0.0, 1.0, 0.8, 0.0, 0.2, 0.4, 1.0, 0.0];
        assert_eq!(beats(&novelty, 3.0, 1.0), [2, 5, 9]);
    }

    #[test]
    fn restricted_search_matches_full_search() {
        let mut seed = 7u64;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 40) as f32 / (1 << 24) as f32
        };
        for true_period in [52.0, 70.0, 86.0, 115.0, 160.0, 200.0] {
            // onsets every `true_period` with a jitter of ±2, some missing, over noise
            let mut novelty: Vec<f32> = (0..NOVELTY_SAMPLES).map(|_| 0.2 * random()).collect();
            let mut t = 30.0 * random();
            while (t as usize) < NOVELTY_SAMPLES {
                if random() > 0.15 {
                    let i = ((t + 4.0 * random() - 2.0).max(0.0) as usize).min(NOVELTY_SAMPLES - 1);
                    novelty[i] = 0.5 + 0.5 * random();
                }
                t += true_period;
            }
            for period in [true_period, true_period * 1.03, true_period / 1.03] {
                assert_eq!(
                    beats(&novelty, period, SCORE_FACTOR),
                    beats_full_search(&novelty, period, SCORE_FACTOR),
                    "period {period}"
                );
            }
        }
    }

    #[test]
    fn line_through_beats() {
        // latest first, 80.5 hops apart, the latest at 1990.25
        let beats = (0..6).map(|k| 1990.25 - 80.5 * k as f32);
        let (period, last) = fit_beats(beats).unwrap();
        assert!((period - 80.5).abs() < 1e-3 && (last - 1990.25).abs() < 1e-3);
        // jittered beats: the line goes between them
        let jittered = [1990.0, 1911.0, 1829.0, 1749.0, 1668.0, 1588.0];
        let (period, last) = fit_beats(jittered.into_iter()).unwrap();
        assert!((period - 80.4).abs() < 0.2 && (last - 1990.0).abs() < 1.0);
        assert_eq!(fit_beats([10.0, 5.0].into_iter()), None);
    }

    #[test]
    fn only_a_clearly_stronger_tempo_challenges() {
        let candidate = |bpm, strength| Candidate { bpm, strength };
        let followed = Some(candidate(128.0, 1.0));
        assert!(challenges(candidate(100.0, 1.3), followed, 128.0));
        assert!(!challenges(candidate(100.0, 1.2), followed, 128.0));
        assert!(challenges(candidate(100.0, 0.1), None, 128.0));
        // double and half tempo never do
        assert!(!challenges(candidate(64.0, 10.0), followed, 128.0));
        assert!(!challenges(candidate(256.0, 10.0), None, 128.0));
        // the followed candidate itself does not
        assert!(!challenges(candidate(128.0, 1.0), followed, 128.0));
    }

    #[test]
    fn clock_counts_each_beat_once() {
        let mut clock = Clock::new(120.0, 0.9);
        // 120 BPM = 2 beats/s; a phase measured just after the beat pulls the clock forward,
        // one measured just before pulls it back
        let mut beats = Vec::new();
        for i in 0..1000 {
            clock.advance(0.005);
            let measured = if i % 2 == 0 { 0.02 } else { 0.98 };
            clock.steer(120.0, (clock.phase + measured).fract());
            beats.push(clock.beats);
        }
        assert!(beats.windows(2).all(|w| w[1] - w[0] <= 1));
        assert!(clock.phase >= 0.0 && clock.phase < 1.0);
        // from 0.9, 5 s at 2 beats/s end at 10.9
        assert_eq!(clock.beats, 10);
    }

    #[test]
    fn clock_corrects_across_the_beat() {
        // clock at 0.98, music at 0.02: the clock must move forward by 0.04, not back by 0.96
        let mut clock = Clock::new(120.0, 0.98);
        clock.steer(120.0, 0.02);
        assert!((clock.correction - K_PHASE * 0.04).abs() < 1e-6);
    }
}
