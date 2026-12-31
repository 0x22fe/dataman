//! Light, dark and 16-colour themes. Meaning is never carried by colour alone.

use dataman_model::UiTheme;
use ratatui::style::{Color, Modifier, Style};

/// Resolved theme used while drawing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ThemeKind {
    /// Light background.
    Light,
    /// Dark background.
    Dark,
    /// Sixteen-colour terminal.
    Sixteen,
}

/// Colours for one theme.
#[derive(Debug, Clone, Copy)]
pub struct Theme {
    /// Kind.
    pub kind: ThemeKind,
    /// Body text.
    pub text: Style,
    /// Dim text.
    pub dim: Style,
    /// One accent colour, plus bold so colour is not the only cue.
    pub accent: Style,
    /// Selected row: accent plus reverse.
    pub selected: Style,
    /// Unavailable row: dim plus a marker in the text.
    pub unavailable: Style,
    /// Error text, plus a leading `!` in the message.
    pub error: Style,
    /// Border.
    pub border: Style,
}

impl Theme {
    /// Resolve `choice`. `auto` uses dark, or sixteen-colour when `NO_COLOR` is unset and the terminal is limited.
    #[must_use]
    pub fn resolve(choice: UiTheme, sixteen: bool) -> Self {
        let kind = match choice {
            UiTheme::Light => ThemeKind::Light,
            UiTheme::Dark => ThemeKind::Dark,
            UiTheme::Sixteen => ThemeKind::Sixteen,
            UiTheme::Auto if sixteen => ThemeKind::Sixteen,
            UiTheme::Auto => ThemeKind::Dark,
        };
        Self::from_kind(kind)
    }

    /// Build a theme from a resolved kind.
    #[must_use]
    pub fn from_kind(kind: ThemeKind) -> Self {
        match kind {
            ThemeKind::Light => Self {
                kind,
                text: Style::default().fg(Color::Black).bg(Color::White),
                dim: Style::default().fg(Color::DarkGray).bg(Color::White),
                accent: Style::default()
                    .fg(Color::Blue)
                    .bg(Color::White)
                    .add_modifier(Modifier::BOLD),
                selected: Style::default()
                    .fg(Color::White)
                    .bg(Color::Blue)
                    .add_modifier(Modifier::BOLD | Modifier::REVERSED),
                unavailable: Style::default()
                    .fg(Color::DarkGray)
                    .bg(Color::White)
                    .add_modifier(Modifier::DIM),
                error: Style::default()
                    .fg(Color::Red)
                    .bg(Color::White)
                    .add_modifier(Modifier::BOLD),
                border: Style::default().fg(Color::Blue).bg(Color::White),
            },
            ThemeKind::Dark => Self {
                kind,
                text: Style::default().fg(Color::White).bg(Color::Black),
                dim: Style::default().fg(Color::Gray).bg(Color::Black),
                accent: Style::default()
                    .fg(Color::Cyan)
                    .bg(Color::Black)
                    .add_modifier(Modifier::BOLD),
                selected: Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(Modifier::BOLD | Modifier::REVERSED),
                unavailable: Style::default()
                    .fg(Color::DarkGray)
                    .bg(Color::Black)
                    .add_modifier(Modifier::DIM),
                error: Style::default()
                    .fg(Color::Red)
                    .bg(Color::Black)
                    .add_modifier(Modifier::BOLD),
                border: Style::default().fg(Color::Cyan).bg(Color::Black),
            },
            ThemeKind::Sixteen => Self {
                kind,
                text: Style::default().fg(Color::White),
                dim: Style::default().fg(Color::Gray),
                accent: Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
                selected: Style::default()
                    .fg(Color::Black)
                    .bg(Color::Cyan)
                    .add_modifier(Modifier::BOLD | Modifier::REVERSED),
                unavailable: Style::default().fg(Color::Gray).add_modifier(Modifier::DIM),
                error: Style::default().fg(Color::Red).add_modifier(Modifier::BOLD),
                border: Style::default().fg(Color::Cyan),
            },
        }
    }
}
