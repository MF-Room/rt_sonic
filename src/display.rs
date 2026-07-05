use std::io::{Write, stdout};

pub fn print_audio_analysis_bars(
    spectral_flux: f32,
    beat: f32,
    bpm: Option<f32>,
    debug_string: &str,
) {
    // Clear three lines by moving to the beginning and clearing three times
    // First clear the current line (BPM line)
    let _ = write!(stdout(), "\r\x1B[K");
    // Move up and clear the time to next beat
    let _ = write!(stdout(), "\x1B[1A\r\x1B[K");
    // Move up and clear the spectral flux line
    let _ = write!(stdout(), "\x1B[1A\r\x1B[K");
    // debug line
    let _ = write!(stdout(), "\x1B[1A\r\x1B[K");

    // Print spectral flux on first line with fixed width padding
    let _ = write!(stdout(), "SF: \t{:6.2} |", spectral_flux);
    print_value_bar_no_label(spectral_flux, 0.0, 10.0);
    let _ = write!(stdout(), "\n");

    // Print energy on second line with fixed width padding
    let _ = write!(stdout(), "Beat: \t{:6.2} |", beat);
    print_value_bar_no_label(beat, 0.0, 1.0);
    let _ = write!(stdout(), "\n");

    // Print BPM on third line
    if let Some(bpm_value) = bpm {
        let _ = write!(stdout(), "BPM: {:6.1}", bpm_value);
    } else {
        let _ = write!(stdout(), "BPM: {:6}", "N/A");
    }

    let _ = write!(stdout(), "{}", debug_string);
    let _ = stdout().flush();
}

pub fn print_value_bar_no_label(value: f32, min: f32, max: f32) {
    // Scale the value to be between min and max for display
    // Use a longer bar width of 50 characters for better visibility
    const BAR_WIDTH: usize = 50;

    // Clamp the value to the range [min, max]
    let clamped_value = value.clamp(min, max);

    // Calculate bar length for the full range
    // This gives us a center point at 0.0
    let bar_length = ((clamped_value - min) * BAR_WIDTH as f32 / (max - min)).round() as usize;

    // Create the bar string with center at 0.0
    let bar = "=".repeat(bar_length);
    let padding = " ".repeat(BAR_WIDTH - bar_length);

    // Print just the bar part (no label)
    let _ = write!(stdout(), "{}{}|", bar, padding);
}
