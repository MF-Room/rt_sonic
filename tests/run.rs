use rt_sonic::{Config, init};

#[test]
fn run() {
    let config = Config::default();
    let _res = init(config, None).unwrap();
    loop {}
}
