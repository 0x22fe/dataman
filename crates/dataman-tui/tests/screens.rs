//! Screen snapshots at 80 by 24 in English, French and Spanish.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use dataman_locale::{Language, Locale};
use dataman_tui::{
    App, Screen, Theme, ThemeKind, UiBackend, UiBusy, UiCommand, UiHome, UiProgress, UiSnapshot,
    UiStats, UiStuck, UiStuckChoice, WizardStep, buffer_text, draw_test, escape_display,
};

struct IdleHost {
    snapshot: UiSnapshot,
}

impl UiBackend for IdleHost {
    fn try_command(&self, _command: UiCommand) -> Result<(), UiBusy> {
        Ok(())
    }
    fn snapshot(&self) -> UiSnapshot {
        self.snapshot.clone()
    }
    fn pause_now(&self) {}
    fn resume_now(&self) {}
    fn cancel_now(&self) {}
    fn decide_stuck_now(&self, _device: &str, _choice: UiStuckChoice) {}
}

fn locale(language: Language) -> Locale {
    Locale::load(language).unwrap()
}

fn host() -> IdleHost {
    IdleHost {
        snapshot: UiSnapshot {
            home: Some(UiHome {
                catalog_age_hours: Some(3),
                unfinished_catalog: false,
                unfinished_wizard: false,
                wizard_step: None,
                wizard_answers: None,
                unfinished_plans: Vec::new(),
            }),
            progress: UiProgress {
                stage: "analyzing".to_string(),
                files_done: 12,
                bytes_done: 4096,
                files_total: Some(40),
                bytes_total: Some(80_000),
                bytes_per_second: Some(1024.0),
                seconds_left: Some(70),
                current_file: Some("docs/a\nb.txt".to_string()),
                waiting: vec![("NAS".to_string(), 5)],
                stuck: Some(UiStuck {
                    device: "NAS".to_string(),
                    path: Some("share/file".to_string()),
                    waited_seconds: 30,
                }),
                errors: vec!["permission".to_string()],
                files_failed: 1,
                paused: false,
                cancelled: false,
            },
            stats: Some(UiStats {
                files: 12,
                bytes: 4096,
                allocated: 4096,
                mime: Vec::new(),
                largest_files: Vec::new(),
                duplicate_savings_bytes: 0,
                compression_savings_bytes: 10,
                analyzed: 12,
                pending: 0,
                skipped: 0,
                failed: 1,
                errors: Vec::new(),
            }),
            ..UiSnapshot::default()
        },
    }
}

fn render(language: Language, screen: Screen) -> String {
    let mut app = App::new(locale(language));
    app.screen = screen;
    app.status = "resume-seen".to_string();
    app.snapshot = host().snapshot();
    let theme = Theme::from_kind(ThemeKind::Dark);
    let buffer = draw_test(&app, &theme, 80, 24).unwrap();
    assert_eq!(buffer.area.width, 80);
    assert_eq!(buffer.area.height, 24);
    buffer_text(&buffer)
}

#[test]
fn screens_fit_eighty_by_twenty_four_in_three_languages() {
    for language in [Language::En, Language::Fr, Language::Es] {
        for screen in [
            Screen::Home,
            Screen::Wizard,
            Screen::Progress,
            Screen::Stats,
            Screen::History,
            Screen::Plan,
            Screen::Help,
            Screen::Unavailable,
            Screen::Resume,
            Screen::DedupeWizard,
            Screen::DedupeReview,
            Screen::OrganizeWizard,
            Screen::OrganizeReview,
        ] {
            let text = render(language, screen);
            let lines: Vec<&str> = text.lines().collect();
            assert_eq!(lines.len(), 24, "{language:?} {screen:?}");
            for line in &lines {
                assert!(
                    line.chars().count() <= 80,
                    "{language:?} {screen:?} overflow: {line}"
                );
            }
            assert!(
                text.contains('?')
                    || text.contains("aide")
                    || text.contains("ayuda")
                    || text.contains("help"),
                "{language:?} {screen:?} missing help hint:\n{text}"
            );
        }
    }
}

#[test]
fn home_lists_commands_and_marks_unavailable_without_colour_alone() {
    let text = render(Language::En, Screen::Home);
    assert!(text.contains("Catalog"), "{text}");
    assert!(text.contains("Deduplicate"), "{text}");
    assert!(text.contains("Organize"), "{text}");
    assert!(
        text.contains("[unavailable]") || text.contains("unavailable"),
        "{text}"
    );
    assert!(text.contains("Catalog age") || text.contains("3"), "{text}");
}

#[test]
fn french_and_spanish_home_use_translated_labels() {
    let french = render(Language::Fr, Screen::Home);
    assert!(french.contains("Catalogue"), "{french}");
    assert!(french.contains("Dédoublonner"), "{french}");
    assert!(french.contains("indisponible"), "{french}");
    let spanish = render(Language::Es, Screen::Home);
    assert!(spanish.contains("Catálogo"), "{spanish}");
    assert!(spanish.contains("Deduplicar"), "{spanish}");
    assert!(spanish.contains("no disponible"), "{spanish}");
}

#[test]
fn progress_escapes_control_characters_in_names() {
    let text = render(Language::En, Screen::Progress);
    assert!(
        !text.contains('\n') || text.contains("\\u{000A}") || text.contains("a\\u{000A}b"),
        "{text}"
    );
    assert_eq!(escape_display("a\nb"), "a\\u{000A}b");
}

#[test]
fn themes_keep_a_text_marker_for_selection() {
    for kind in [ThemeKind::Light, ThemeKind::Dark, ThemeKind::Sixteen] {
        let mut app = App::new(locale(Language::En));
        app.status = "resume-seen".to_string();
        app.snapshot = host().snapshot();
        let buffer = draw_test(&app, &Theme::from_kind(kind), 80, 24).unwrap();
        let text = buffer_text(&buffer);
        assert!(text.contains('>'), "{kind:?}: {text}");
    }
}

#[test]
fn help_and_escape_hints_are_on_every_home_screen() {
    let text = render(Language::En, Screen::Home);
    assert!(text.contains("Esc") || text.contains("esc"), "{text}");
    assert!(text.contains('?'), "{text}");
}

#[test]
fn resume_restores_saved_wizard_answers() {
    let host = IdleHost {
        snapshot: UiSnapshot {
            home: Some(UiHome {
                catalog_age_hours: None,
                unfinished_catalog: false,
                unfinished_wizard: true,
                wizard_step: Some(1),
                wizard_answers: Some(
                    "{\"folder\":\"/tmp/docs\",\"exclude_network\":false,\"metadata_only\":true,\"archives\":\"user\",\"include_system\":false,\"include_application\":true}"
                        .to_string(),
                ),
                unfinished_plans: Vec::new(),
            }),
            ..UiSnapshot::default()
        },
    };
    let mut app = App::new(locale(Language::En));
    app.poll(&host);
    assert_eq!(app.screen, Screen::Resume);
    app.on_key("y", &host);
    assert_eq!(app.screen, Screen::Wizard);
    assert_eq!(app.wizard_step, WizardStep::Devices);
    assert_eq!(app.wizard.folder, "/tmp/docs");
    assert!(!app.wizard.exclude_network);
    assert!(app.wizard.metadata_only);
    assert_eq!(app.wizard.archives, "user");
    assert!(!app.wizard.include_system);
}
