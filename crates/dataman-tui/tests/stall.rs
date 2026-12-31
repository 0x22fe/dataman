//! UI stall test: keys still show while work hangs, and quit stays under 2 s.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Mutex;
use std::time::{Duration, Instant};

use dataman_locale::{Language, Locale};
use dataman_tui::{
    App, Screen, UiBackend, UiBusy, UiCommand, UiProgress, UiSnapshot, UiStuckChoice, step_test,
    test_theme,
};

struct HangHost {
    snapshot: Mutex<UiSnapshot>,
}

impl HangHost {
    fn new() -> Self {
        Self {
            snapshot: Mutex::new(UiSnapshot {
                catalog_running: true,
                busy: true,
                progress: UiProgress {
                    stage: "analyzing".to_string(),
                    files_done: 1,
                    current_file: Some("hung.bin".to_string()),
                    waiting: vec![("disk".to_string(), 40)],
                    ..UiProgress::default()
                },
                ..UiSnapshot::default()
            }),
        }
    }
}

impl UiBackend for HangHost {
    fn try_command(&self, _command: UiCommand) -> Result<(), UiBusy> {
        Ok(())
    }
    fn snapshot(&self) -> UiSnapshot {
        self.snapshot
            .try_lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }
    fn pause_now(&self) {}
    fn resume_now(&self) {}
    fn cancel_now(&self) {}
    fn decide_stuck_now(&self, _device: &str, _choice: UiStuckChoice) {}
}

#[test]
fn ui_stall_keys_and_quit_stay_responsive() {
    let host = HangHost::new();
    let mut app = App::new(Locale::load(Language::En).unwrap());
    app.screen = Screen::Progress;
    app.status = "resume-seen".to_string();
    let theme = test_theme();
    for key in ["p", "down", "?", "esc", "1"] {
        let started = Instant::now();
        let text = step_test(&mut app, &host, key, &theme).unwrap();
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_millis(100),
            "key {key} took {elapsed:?} to show"
        );
        assert!(
            text.contains(key) || app.last_key == key,
            "key {key} did not show: {text}"
        );
    }
    app.screen = Screen::Home;
    let started = Instant::now();
    app.on_key("q", &host);
    assert!(app.quit);
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "quit took {:?}",
        started.elapsed()
    );
}
