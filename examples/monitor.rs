//! Live monitor of an input device: onset strength, beat, tempo.
//!
//! `cargo run --release --example monitor`, pick the device, then type an approximate BPM and Enter
//! to set the tempo, Esc to quit.

use std::error::Error;
use std::time::Duration;

use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind};
use ratatui::layout::{Constraint, Layout};
use ratatui::widgets::{Block, Gauge, Paragraph};
use ratatui::{DefaultTerminal, Frame};
use rt_sonic::{AudioAnalysis, Config, Data, init};

fn main() -> Result<(), Box<dyn Error>> {
    let analysis = init(Config::default(), None)?;
    let terminal = ratatui::init();
    let result = run(terminal, &analysis);
    ratatui::restore();
    Ok(result?)
}

fn run(mut terminal: DefaultTerminal, analysis: &AudioAnalysis) -> std::io::Result<()> {
    let mut bpm_input = String::new();
    loop {
        let data = analysis.snapshot();
        terminal.draw(|frame| draw(frame, &data, &bpm_input))?;

        if !event::poll(Duration::from_millis(20))? {
            continue;
        }
        let Event::Key(key) = event::read()? else {
            continue;
        };
        if key.kind != KeyEventKind::Press {
            continue;
        }
        match key.code {
            KeyCode::Esc => return Ok(()),
            KeyCode::Char(c) if c.is_ascii_digit() || c == '.' => bpm_input.push(c),
            KeyCode::Backspace => {
                bpm_input.pop();
            }
            KeyCode::Enter => {
                if let Ok(bpm) = bpm_input.parse() {
                    analysis.set_approximate_bpm_value(bpm);
                }
                bpm_input.clear();
            }
            _ => {}
        }
    }
}

fn draw(frame: &mut Frame, data: &Data, bpm_input: &str) {
    let [flux, beat, tempo, input] =
        Layout::vertical([Constraint::Length(3); 4]).areas(frame.area());

    let flux_gauge = Gauge::default()
        .block(Block::bordered().title("Spectral flux"))
        .ratio((data.spectral_flux / 10.0).clamp(0.0, 1.0).into())
        .label(format!("{:.2}", data.spectral_flux));
    frame.render_widget(flux_gauge, flux);

    let beat_gauge = Gauge::default()
        .block(Block::bordered().title("Beat"))
        .ratio(data.phase.into())
        .label(format!("{:.2}", data.phase));
    frame.render_widget(beat_gauge, beat);

    let tempo_text = match data.bpm {
        Some(bpm) => format!("{bpm:.1} BPM, beat {}", data.onset_count),
        None => "searching...".to_string(),
    } + &format!(" ({} dropouts)", data.dropouts);
    frame.render_widget(
        Paragraph::new(tempo_text).block(Block::bordered().title("Tempo")),
        tempo,
    );

    frame.render_widget(
        Paragraph::new(bpm_input)
            .block(Block::bordered().title("Approximate BPM (type, then Enter)")),
        input,
    );
}
