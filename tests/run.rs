use std::{
    io,
    time::{Duration, Instant},
};

use crossterm::{
    event::{self, Event, KeyCode, KeyEventKind},
    execute,
    terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
};

use ratatui::{Terminal, backend::CrosstermBackend};

use rt_sonic::{Config, init};

use rt_sonic::{DisplayState, draw};

#[test]
fn run() -> io::Result<()> {
    let config = Config::default().with_energy_frequency_range(20.0, 200.0);

    let mut handle = init(config, None).unwrap();

    enable_raw_mode()?;

    let mut stdout = io::stdout();

    execute!(stdout, EnterAlternateScreen)?;

    let backend = CrosstermBackend::new(stdout);

    let mut terminal = Terminal::new(backend)?;

    let mut state = DisplayState {
        spectral_flux: 0.0,
        beat: 0.0,
        bpm: None,
        debug: String::new(),
        bpm_input: String::new(),
    };

    let tick_rate = Duration::from_millis(20);

    loop {
        state.spectral_flux = handle.get_spectral_flux();
        state.beat = handle.get_ratio_to_next_beat();
        state.bpm = handle.get_bpm();
        state.debug = format!("{:?}", handle.get_data().lock().unwrap().top_beat_sequences);

        terminal.draw(|f| draw(f, &state))?;

        let timeout = tick_rate;

        if event::poll(timeout)? {
            if let Event::Key(key) = event::read()? {
                if key.kind == KeyEventKind::Press {
                    match key.code {
                        KeyCode::Esc => break,

                        KeyCode::Char(c) if c.is_ascii_digit() || c == '.' => {
                            state.bpm_input.push(c);
                        }

                        KeyCode::Backspace => {
                            state.bpm_input.pop();
                        }

                        KeyCode::Enter => {
                            if let Ok(v) = state.bpm_input.parse::<f32>() {
                                handle.set_approximate_bpm_value(v);
                            }

                            state.bpm_input.clear();
                        }

                        _ => {}
                    }
                }
            }
        }
    }

    disable_raw_mode()?;

    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;

    terminal.show_cursor()?;

    Ok(())
}
