use std::{thread::sleep, time::Duration};

use rt_sonic::{Config, init};

#[test]
fn run() {
    let config = Config::default().with_energy_frequency_range(20.0, 200.0);
    let res = init(config, None).unwrap();

    loop {
        // Print the spectral flux, energy, and onset counter (overwriting previous output)
        // rt_sonic::print_audio_analysis_bars(
        //     res.get_spectral_flux(),
        //     res.get_energy(),
        //     res.get_bpm(),
        // );

        // println!("plausible bpm values: {:?}", res.get_bpms());
        // if res.get_beat() {
        //     println!("beat");
        // }
        // println!("bpm values: {:?}", res.get_bpm_delta());

        sleep(Duration::from_millis(30));
    }
}
