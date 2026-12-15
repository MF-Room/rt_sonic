/// Errors returned by [`init`](crate::init).
#[derive(thiserror::Error, Debug)]
#[non_exhaustive]
pub enum Error {
    /// The audio backend failed: listing the devices, reading the configuration of the device, or
    /// opening or starting its stream.
    #[error("audio error: {0}")]
    Audio(#[from] cpal::Error),
    /// Reading the device id from the terminal failed.
    #[error("could not read the device id: {0}")]
    ReadLine(#[from] promptly::ReadlineError),
    /// No input device has this id.
    #[error("no input device with id {0}")]
    InvalidDevice(u32),
    /// The analysis thread could not be started.
    #[error("could not start the analysis thread: {0}")]
    Thread(std::io::Error),
    /// The device delivers samples in a format that cannot be analysed.
    #[error("unsupported sample format {0}")]
    UnsupportedSampleFormat(cpal::SampleFormat),
}
