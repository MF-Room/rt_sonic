use ratatui::{
    prelude::*,
    widgets::{Block, Borders, Gauge, Paragraph},
};

pub struct DisplayState {
    pub spectral_flux: f32,
    pub beat: f32,
    pub bpm: Option<f32>,
    pub debug: String,

    pub bpm_input: String,
}

pub fn draw(frame: &mut Frame, state: &DisplayState) {
    let layout = Layout::vertical([
        Constraint::Length(3),
        Constraint::Length(3),
        Constraint::Length(3),
        Constraint::Length(3),
        Constraint::Min(1),
    ]);

    let areas = layout.split(frame.area());

    let sf = (state.spectral_flux / 10.0).clamp(0.0, 1.0);

    frame.render_widget(
        Gauge::default()
            .block(
                Block::default()
                    .title("Spectral Flux")
                    .borders(Borders::ALL),
            )
            .ratio(sf as f64)
            .label(format!("{:.2}", state.spectral_flux)),
        areas[0],
    );

    frame.render_widget(
        Gauge::default()
            .block(Block::default().title("Beat").borders(Borders::ALL))
            .ratio(state.beat.clamp(0.0, 1.0) as f64)
            .label(format!("{:.2}", state.beat)),
        areas[1],
    );

    frame.render_widget(
        Paragraph::new(match state.bpm {
            Some(v) => format!("Detected BPM: {:.1}", v),
            None => "Detected BPM: N/A".to_string(),
        })
        .block(Block::default().title("BPM").borders(Borders::ALL)),
        areas[2],
    );

    frame.render_widget(
        Paragraph::new(state.bpm_input.as_str()).block(
            Block::default()
                .title("Approximate BPM (type + Enter)")
                .borders(Borders::ALL),
        ),
        areas[3],
    );

    frame.render_widget(
        Paragraph::new(state.debug.as_str())
            .block(Block::default().title("Debug").borders(Borders::ALL)),
        areas[4],
    );
}
