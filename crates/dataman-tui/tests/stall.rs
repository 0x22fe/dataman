//! UI stall test: keys still show while work hangs, and quit stays under 2 s.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Mutex;
use std::time::{Duration, Instant};

use dataman_locale::{Language, Locale};
use dataman_tui::{
    App, Screen, UiBackend, UiBusy, UiCommand, UiDedupePlan, UiDedupeSet, UiProgress, UiSnapshot,
    UiStuckChoice, draw_test, step_test, test_theme,
};

struct HangHost {
    snapshot: Mutex<UiSnapshot>,
    commands: Mutex<Vec<UiCommand>>,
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
                dedupe: Some(review_plan()),
                ..UiSnapshot::default()
            }),
            commands: Mutex::new(Vec::new()),
        }
    }

    fn queued_patch(&self) -> bool {
        self.commands.try_lock().is_ok_and(|commands| {
            commands.iter().any(|command| {
                matches!(
                    command,
                    UiCommand::StartPatch { original, keeper }
                        if original == "edit.txt" && keeper == "keep.txt"
                )
            })
        })
    }
}

fn review_plan() -> UiDedupePlan {
    UiDedupePlan {
        id: "plan".to_string(),
        digest: "digest".to_string(),
        approved: false,
        sets: vec![UiDedupeSet {
            title: "near".to_string(),
            reason: "near".to_string(),
            copies: 2,
            size: 8192,
            names: vec!["keep.txt".to_string(), "edit.txt".to_string()],
            kept: vec![true, false],
            keep_all: false,
            preview: Vec::new(),
        }],
        removals: 1,
        empty_files: 0,
    }
}

impl UiBackend for HangHost {
    fn try_command(&self, command: UiCommand) -> Result<(), UiBusy> {
        if let Ok(mut commands) = self.commands.try_lock() {
            commands.push(command);
        }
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

fn show_key(app: &mut App, host: &HangHost, key: &str, theme: &dataman_tui::Theme) {
    let started = Instant::now();
    let text = step_test(app, host, key, theme).unwrap();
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

#[test]
fn ui_stall_keys_and_quit_stay_responsive() {
    let host = HangHost::new();
    let mut app = App::new(Locale::load(Language::En).unwrap());
    app.screen = Screen::Progress;
    app.status = "resume-seen".to_string();
    let theme = test_theme();
    app.poll(&host);
    draw_test(&app, &theme, 80, 24).unwrap();
    for key in ["p", "down", "?", "esc", "1"] {
        show_key(&mut app, &host, key, &theme);
    }
    app.screen = Screen::DedupeReview;
    app.poll(&host);
    show_key(&mut app, &host, "p", &theme);
    assert!(
        host.queued_patch(),
        "review p did not queue a patch plan: {:?}",
        host.commands.try_lock().ok()
    );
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
