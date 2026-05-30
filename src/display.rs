use std::io::{Write, stdout};

pub fn print_audio_analysis_bars(spectral_flux: f32, energy: f32, bpm: Option<f32>) {
    // Clear three lines by moving to the beginning and clearing three times
    // First clear the current line (BPM line)
    let _ = write!(stdout(), "\r\x1B[K");
    // Move up and clear the energy line
    let _ = write!(stdout(), "\x1B[1A\r\x1B[K");
    // Move up and clear the spectral flux line
    let _ = write!(stdout(), "\x1B[1A\r\x1B[K");

    // Print spectral flux on first line with fixed width padding
    let _ = write!(stdout(), "SF: {:6.2} |", spectral_flux);
    print_value_bar_no_label(spectral_flux);
    let _ = write!(stdout(), "\n");

    // Print energy on second line with fixed width padding
    let _ = write!(stdout(), "E:  {:6.2} |", energy);
    print_value_bar_no_label(energy);
    let _ = write!(stdout(), "\n");

    // Print BPM on third line
    if let Some(bpm_value) = bpm {
        let _ = write!(stdout(), "BPM: {:6.1}", bpm_value);
    } else {
        let _ = write!(stdout(), "BPM: {:6}", "N/A");
    }
    let _ = stdout().flush();
}

pub fn print_value_bar_no_label(value: f32) {
    // Scale the value to be between -4.0 and 4.0 for display
    // Use a longer bar width of 50 characters for better visibility
    const BAR_WIDTH: usize = 50;
    const MAX_VALUE: f32 = 4.0;
    const MIN_VALUE: f32 = -4.0;

    // Clamp the value to the range [-4.0, 4.0]
    let clamped_value = value.clamp(MIN_VALUE, MAX_VALUE);

    // Calculate bar length for the full range (-4.0 to 4.0)
    // This gives us a center point at 0.0
    let bar_length =
        ((clamped_value - MIN_VALUE) * BAR_WIDTH as f32 / (MAX_VALUE - MIN_VALUE)).round() as usize;

    // Create the bar string with center at 0.0
    let bar = "=".repeat(bar_length);
    let padding = " ".repeat(BAR_WIDTH - bar_length);

    // Print just the bar part (no label)
    let _ = write!(stdout(), "{}{}|", bar, padding);
}
