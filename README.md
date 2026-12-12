# rt_sonic

Real-time tempo and beat tracking from an audio input, for light shows and sequencers that follow
the music (used by dmx_seq).

It listens to an input device and gives:

- the **tempo** (BPM);
- the **phase**, the position within the current beat, from 0 (on the beat) to 1;
- the **beat count** since the tempo was found;
- the **spectral flux**, how much new sound just started;
- the **dropouts**, how many times audio was lost (device overruns).

```rust
let analysis = rt_sonic::init(rt_sonic::Config::default(), None)?; // lists devices, asks for one
loop {
    let data = analysis.snapshot();
    println!("{:?} BPM, phase {:.2}, beat {}", data.bpm, data.phase, data.onset_count);
}
```

If the tempo found is half or double the real one, give it the right one with
`analysis.set_approximate_bpm_value(bpm)`.

## How it works

The audio callback only hands the samples over to an analysis thread through a wait-free ring buffer,
so that it always returns in time. Every 256 samples (5.8 ms at 44.1 kHz), that thread:

1. the spectral flux of the last 1024 samples measures the onsets;
2. the autocorrelation of the last ~11.6 s of spectral flux, the latest seconds weighing most, gives
   the candidate tempos: the one closest to the beat clock's is followed, another one takes over
   when its peak stays clearly higher for a second;
3. a dynamic program ([Müller, FMP C6S3](https://www.audiolabs-erlangen.de/resources/MIR/FMP/C6/C6S3_BeatTracking.html))
   finds the beats in that window at this tempo, and a line through the latest 6 of them gives the
   current tempo and phase;
4. a beat clock follows them smoothly and keeps running through breaks.

A tempo change is followed in about 3 s (2.7–4.3 s in the tests, from 128 → 132 to 174 → 100 BPM).
For four-on-the-floor music, restricting the spectral flux to the kick
(`Config::default().with_spectral_flux_frequency_range(20.0, 150.0)`) keeps loud claps and hats from
making it lock on half the tempo.

The device is opened in its default configuration: any sample rate, channel count and sample format.
Stream errors other than overruns are reported through the [`log`](https://docs.rs/log) crate.

## Monitor

```sh
cargo run --release --example monitor
```

Shows the spectral flux, the beat and the tempo of the device you pick. Type a BPM and Enter to set
the tempo, Esc to quit.

## Tests

`cargo test` runs synthetic tracks through the whole analysis, no audio device needed:

- click tracks (90 to 174 BPM, 44.1 and 48 kHz, with and without offbeat hats) and a groove with
  ghost notes and timing jitter: checks the tempo, the phase and the beat count;
- tempo steps, jumps, a DJ-style ramp and a breakdown: checks how fast the tempo and phase follow
  (the times are printed with `cargo test -- --nocapture`).

## License

[LGPL-2.1](LICENSE).
