use rt_sonic::{Config, init};

#[test]
fn run() {
    let config = Config::default().with_energy_frequency_range(20.0, 200.0);
    let _res = init(config, None).unwrap();
    loop {}
}
