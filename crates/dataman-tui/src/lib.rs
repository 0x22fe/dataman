//! Terminal screens and wizards.
//!
//! The UI thread only handles input and draws. This crate does not open files
//! or databases. Work is sent to a [`UiBackend`] that never blocks the caller.

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

mod app;
mod backend;
mod draw;
mod text;
mod theme;

use std::io::{self, stdout};
use std::panic;
use std::time::Duration;

use crossterm::event::{
    self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode, KeyEvent, KeyModifiers,
    MouseButton, MouseEventKind,
};
use crossterm::execute;
use crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use dataman_locale::Locale;
use dataman_model::{UiConfig, UiTheme};
use ratatui::Terminal;
use ratatui::backend::{Backend, CrosstermBackend, TestBackend};

pub use app::{App, DedupeStep, HomeItem, OrganizeStep, Screen, WizardStep};
pub use backend::{
    UiBackend, UiBusy, UiCatalogRequest, UiCommand, UiDedupePlan, UiDedupeRequest, UiDedupeSet,
    UiDevice, UiHistoryFile, UiHistoryLine, UiHistoryShow, UiHome, UiOrganizeMove, UiOrganizePlan,
    UiOrganizeRequest, UiPlanLine, UiPlanShow, UiProgress, UiSnapshot, UiStats, UiStatsLine,
    UiStuck, UiStuckChoice,
};
pub use draw::draw;
pub use text::{clip, display_path, escape_display};
pub use theme::{Theme, ThemeKind};

/// Settings for one TUI session.
#[derive(Clone)]
pub struct TuiOptions {
    /// Loaded translations.
    pub locale: Locale,
    /// Interface settings.
    pub ui: UiConfig,
}

/// Restore the terminal after a crash or a normal exit.
pub fn restore_terminal() {
    let _ = disable_raw_mode();
    let mut out = stdout();
    let _ = execute!(out, LeaveAlternateScreen, DisableMouseCapture);
}

fn install_restore_hook() {
    let previous = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        restore_terminal();
        previous(info);
    }));
}

/// Run the TUI until the user quits.
///
/// # Errors
///
/// Returns an I/O error when the terminal cannot be opened or drawn.
pub fn run(options: TuiOptions, backend: &dyn UiBackend) -> io::Result<()> {
    install_restore_hook();
    enable_raw_mode()?;
    let mut out = stdout();
    execute!(out, EnterAlternateScreen)?;
    if options.ui.mouse {
        execute!(out, EnableMouseCapture)?;
    }
    let result = run_loop(options, backend);
    restore_terminal();
    result
}

fn run_loop(options: TuiOptions, host: &dyn UiBackend) -> io::Result<()> {
    let stdout = stdout();
    let terminal_backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(terminal_backend)?;
    let theme = Theme::resolve(options.ui.theme, sixteen_colour());
    let mut app = App::new(options.locale);
    let _ = host.try_command(UiCommand::LoadHome);
    loop {
        app.poll(host);
        terminal.draw(|frame| draw(frame, &app, &theme))?;
        if app.quit {
            host.cancel_now();
            return Ok(());
        }
        if event::poll(Duration::from_millis(50))? {
            match event::read() {
                Ok(Event::Key(key)) if key.kind == event::KeyEventKind::Press => {
                    if let Some(name) = key_name(key) {
                        app.on_key(&name, host);
                    }
                }
                Ok(Event::Mouse(mouse))
                    if options.ui.mouse
                        && mouse.kind == MouseEventKind::Down(MouseButton::Left) =>
                {
                    app.on_key("enter", host);
                }
                Ok(_) => {}
                Err(error) => return Err(error),
            }
        }
    }
}

fn sixteen_colour() -> bool {
    std::env::var_os("NO_COLOR").is_some()
        || std::env::var("TERM").is_ok_and(|term| term == "dumb" || term.contains("16"))
}

fn key_name(key: KeyEvent) -> Option<String> {
    if key.modifiers.contains(KeyModifiers::CONTROL) && key.code == KeyCode::Char('c') {
        return Some("q".to_string());
    }
    Some(match key.code {
        KeyCode::Esc => "esc".to_string(),
        KeyCode::Enter => "enter".to_string(),
        KeyCode::Up => "up".to_string(),
        KeyCode::Down => "down".to_string(),
        KeyCode::Left => "left".to_string(),
        KeyCode::Right => "right".to_string(),
        KeyCode::Backspace => "backspace".to_string(),
        KeyCode::Char(' ') => "space".to_string(),
        KeyCode::Char(ch) => ch.to_string(),
        _ => return None,
    })
}

/// Draw `app` into a test buffer of `width` by `height`.
///
/// # Errors
///
/// Returns an I/O error when the test backend cannot draw.
pub fn draw_test(
    app: &App,
    theme: &Theme,
    width: u16,
    height: u16,
) -> io::Result<ratatui::buffer::Buffer> {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).unwrap_or_else(|never| match never {});
    terminal
        .draw(|frame| draw(frame, app, theme))
        .unwrap_or_else(|never| match never {});
    Ok(terminal.backend().buffer().clone())
}

/// Buffer contents as lines of text.
#[must_use]
pub fn buffer_text(buffer: &ratatui::buffer::Buffer) -> String {
    let area = buffer.area;
    let mut out = String::new();
    for y in 0..area.height {
        for x in 0..area.width {
            out.push_str(buffer[(x, y)].symbol());
        }
        out.push('\n');
    }
    out
}

/// Drive one input and redraw, returning the buffer text. Used by tests.
///
/// # Errors
///
/// Returns an I/O error when drawing fails.
pub fn step_test(
    app: &mut App,
    host: &dyn UiBackend,
    key: &str,
    theme: &Theme,
) -> io::Result<String> {
    app.on_key(key, host);
    app.poll(host);
    let buffer = draw_test(app, theme, 80, 24)?;
    Ok(buffer_text(&buffer))
}

/// True when `backend` can report a size. Kept so tests can name the trait.
pub fn backend_ready<B: Backend>(backend: &B) -> bool {
    backend.size().is_ok()
}

/// Default dark theme for tests.
#[must_use]
pub fn test_theme() -> Theme {
    Theme::resolve(UiTheme::Dark, false)
}
