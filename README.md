# rt_sonic

[![crates.io](https://img.shields.io/crates/v/rt_sonic.svg)](https://crates.io/crates/rt_sonic)
[![docs.rs](https://img.shields.io/docsrs/rt_sonic)](https://docs.rs/rt_sonic)
[![CI](https://github.com/MF-Room/rt_sonic/actions/workflows/ci.yml/badge.svg)](https://github.com/MF-Room/rt_sonic/actions/workflows/ci.yml)
[![License: LGPL v2.1](https://img.shields.io/badge/License-LGPL_v2.1-blue.svg)](LICENSE)

Real-time tempo and beat tracking from an audio input, for light shows and sequencers that follow
the music.

It listens to an input device and gives:

- the **tempo** (BPM);
- the **phase**, the position within the current beat, from 0 (on the beat) to 1;
- the **beat count** since the tempo was found;
- the **spectral flux**, how much new sound just started;
- the **dropouts**, how many times audio was lost (device overruns).

## Usage

```toml
[dependencies]
rt_sonic = "0.1.0"
```

```rust
use std::thread::sleep;
use std::time::Duration;

fn main() -> Result<(), rt_sonic::Error> {
    // lists the input devices on stdout and asks for one
    let analysis = rt_sonic::init(rt_sonic::Config::default(), None)?;
    loop {
        let data = analysis.snapshot();
        if let Some(bpm) = data.bpm {
            println!("{bpm:.1} BPM, phase {:.2}, beat {}", data.phase, data.beat_count);
        }
        sleep(Duration::from_millis(100));
    }
}
```

`init(config, Some(id))` opens the input device `id` without asking. The device is opened in its
default configuration: any sample rate, channel count and sample format. The device, its
configuration and stream errors other than overruns are reported through the
[`log`](https://docs.rs/log) crate.

If the tempo found is half or double the real one, give it the right one with
`analysis.set_bpm(bpm)`.

On Linux, the audio goes through ALSA: building needs its headers and pkg-config
(`libasound2-dev` and `pkg-config` on Debian and Ubuntu, `alsa-lib` and `pkg-config` on NixOS).

## How it works

The audio callback only hands the samples over to an analysis thread through a wait-free ring buffer,
so that it always returns in time. Every 256 samples (5.8 ms at 44.1 kHz), that thread:

1. measures how much new sound just started: the spectral flux of the last 1024 samples;
2. finds the candidate tempos in the autocorrelation of the last ~11.6 s of spectral flux, the latest
   seconds weighing most: it follows the one closest to the beat clock's tempo, and switches to
   another one when its peak stays clearly higher for a second;
3. finds the beats in that window at this tempo with a dynamic program
   ([Müller, FMP C6S3](https://www.audiolabs-erlangen.de/resources/MIR/FMP/C6/C6S3_BeatTracking.html)),
   and the current tempo and phase from a line through the latest 6 of them;
4. steers a beat clock toward them, so that the readings move smoothly and keep running through
   breaks.

## Limits

- A tempo change takes about 3 s to follow (2.7 to 4.3 s in the tests, from 128 → 132 to
  174 → 100 BPM).
- The tempo found can be half the real one when a clap or a snare on 2 and 4 is louder than the
  kick. For four-on-the-floor music, restricting the spectral flux to the kick avoids it:
  `Config::default().with_spectral_flux_frequency_range(20.0, 150.0)`.
- The beat clock never switches to double or half its tempo by itself: give it the right one with
  `set_bpm`.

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

Licensed under the GNU Lesser General Public License, version 2.1 only (`LGPL-2.1-only`). See
[LICENSE](LICENSE).

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in
rt_sonic by you shall be licensed as LGPL-2.1-only, without any additional terms or conditions.
