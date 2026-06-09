use cpal::{
    BuildStreamError, DefaultStreamConfigError, DeviceNameError, DevicesError, PlayStreamError,
};
use promptly::ReadlineError;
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
