//! Draw every screen at the current terminal size.

use dataman_locale::{format_decimal, format_integer};
use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Paragraph, Wrap};

use crate::app::{App, DedupeStep, HomeItem, OrganizeStep, Screen, WizardStep};
use crate::text::{clip, display_path, escape_display};
use crate::theme::Theme;

/// Draw `app` into `frame`.
pub fn draw(frame: &mut Frame<'_>, app: &App, theme: &Theme) {
    let area = frame.area();
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(3), Constraint::Length(2)])
        .split(area);
    let title = title_for(app);
    let block = Block::default()
        .title(clip(&title, area.width.saturating_sub(2) as usize))
        .borders(Borders::ALL)
        .border_style(theme.border)
        .style(theme.text);
    let inner = block.inner(chunks[0]);
    frame.render_widget(block, chunks[0]);
    let lines = body_lines(app, theme, inner.width as usize);
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
    let hints = hint_line(app);
    frame.render_widget(
        Paragraph::new(clip(&hints, area.width as usize)).style(theme.dim),
        chunks[1],
    );
}

fn title_for(app: &App) -> String {
    match app.screen {
        Screen::Resume => app.locale.text("tui-resume-title"),
        Screen::Home => app.locale.text("tui-home-title"),
        Screen::Unavailable => app.locale.text("tui-unavailable-title"),
        Screen::Wizard => app.locale.text("tui-wizard-title"),
        Screen::DedupeWizard | Screen::DedupeReview => app.locale.text("tui-dedupe-title"),
        Screen::OrganizeWizard | Screen::OrganizeReview => app.locale.text("tui-organize-title"),
        Screen::Progress => app.locale.text("tui-progress-title"),
        Screen::Stats => app.locale.text("tui-stats-title"),
        Screen::History => app.locale.text("tui-history-title"),
        Screen::Plan => app.locale.text("tui-plan-title"),
        Screen::Help => app.locale.text("tui-help-title"),
    }
}

fn hint_line(app: &App) -> String {
    match app.screen {
        Screen::Progress => app.locale.text("tui-hints-progress"),
        Screen::Wizard | Screen::DedupeWizard | Screen::OrganizeWizard => {
            app.locale.text("tui-hints-wizard")
        }
        Screen::DedupeReview => app.locale.text("tui-hints-dedupe"),
        Screen::OrganizeReview => app.locale.text("tui-hints-organize"),
        Screen::Help => app.locale.text("tui-hints-help"),
        Screen::Plan => app.locale.text("tui-hints-plan"),
        Screen::History => app.locale.text("tui-hints-history"),
        _ => app.locale.text("tui-hints-home"),
    }
}

fn body_lines(app: &App, theme: &Theme, width: usize) -> Vec<Line<'static>> {
    let mut lines = Vec::new();
    match app.screen {
        Screen::Help => {
            lines.push(plain(app.locale.text("tui-help-body"), theme, width));
        }
        Screen::Resume => {
            lines.push(plain(app.locale.text("tui-resume-body"), theme, width));
            lines.push(plain(app.locale.text("tui-resume-keys"), theme, width));
        }
        Screen::Home => home_lines(app, theme, width, &mut lines),
        Screen::Unavailable => {
            let item = HomeItem::all()[app.home_index];
            lines.push(plain(
                app.locale
                    .text_args("tui-unavailable-body", &[("name", home_label(app, item))]),
                theme,
                width,
            ));
        }
        Screen::Wizard => wizard_lines(app, theme, width, &mut lines),
        Screen::DedupeWizard => dedupe_wizard_lines(app, theme, width, &mut lines),
        Screen::DedupeReview => dedupe_review_lines(app, theme, width, &mut lines),
        Screen::OrganizeWizard => organize_wizard_lines(app, theme, width, &mut lines),
        Screen::OrganizeReview => organize_review_lines(app, theme, width, &mut lines),
        Screen::Progress => progress_lines(app, theme, width, &mut lines),
        Screen::Stats => stats_lines(app, theme, width, &mut lines),
        Screen::History => history_lines(app, theme, width, &mut lines),
        Screen::Plan => plan_lines(app, theme, width, &mut lines),
    }
    if !app.status.is_empty() && app.status != "resume-seen" {
        lines.push(Line::from(Span::styled(
            clip(&escape_display(&app.status), width),
            theme.accent,
        )));
    }
    if let Some(error) = &app.snapshot.error {
        let text = if error.contains("can't be restored") {
            app.locale.text("patch-clone-warning-plain")
        } else {
            error.clone()
        };
        lines.push(Line::from(Span::styled(
            clip(&format!("! {}", escape_display(&text)), width),
            theme.error,
        )));
    }
    if !app.last_key.is_empty() {
        lines.push(plain(
            app.locale
                .text_args("tui-last-key", &[("key", app.last_key.clone())]),
            theme,
            width,
        ));
    }
    lines
}

fn home_lines(app: &App, theme: &Theme, width: usize, lines: &mut Vec<Line<'static>>) {
    for (index, item) in HomeItem::all().iter().enumerate() {
        let marker = if index == app.home_index { ">" } else { " " };
        let mut label = format!("{marker} {}", home_label(app, *item));
        if item.unavailable() {
            label.push_str("  [");
            label.push_str(&app.locale.text("tui-unavailable"));
            label.push(']');
        }
        let style = if index == app.home_index {
            theme.selected
        } else if item.unavailable() {
            theme.unavailable
        } else {
            theme.text
        };
        lines.push(Line::from(Span::styled(clip(&label, width), style)));
    }
    lines.push(Line::from(""));
    let age = match app
        .snapshot
        .home
        .as_ref()
        .and_then(|home| home.catalog_age_hours)
    {
        Some(hours) => app.locale.text_args(
            "tui-catalog-age",
            &[(
                "hours",
                format_integer(
                    app.locale.language(),
                    i64::try_from(hours).unwrap_or(i64::MAX),
                ),
            )],
        ),
        None => app.locale.text("tui-catalog-never"),
    };
    lines.push(plain(age, theme, width));
    if app.snapshot.home.as_ref().is_some_and(|home| {
        home.unfinished_catalog || home.unfinished_wizard || !home.unfinished_plans.is_empty()
    }) {
        lines.push(plain(app.locale.text("tui-unfinished"), theme, width));
    }
}

fn wizard_lines(app: &App, theme: &Theme, width: usize, lines: &mut Vec<Line<'static>>) {
    let step = match app.wizard_step {
        WizardStep::Folders => "tui-wizard-folders",
        WizardStep::Devices => "tui-wizard-devices",
        WizardStep::Analyze => "tui-wizard-analyze",
        WizardStep::Archives => "tui-wizard-archives",
        WizardStep::Content => "tui-wizard-content",
        WizardStep::Live => "tui-wizard-live",
        WizardStep::Summary => "tui-wizard-summary",
    };
    lines.push(plain(app.locale.text(step), theme, width));
    match app.wizard_step {
        WizardStep::Folders => {
            lines.push(plain(
                format!(
                    "{} {}",
                    app.locale.text("tui-folder"),
                    display_path(&app.wizard.folder)
                ),
                theme,
                width,
            ));
        }
        WizardStep::Devices => {
            let mark = if app.wizard.exclude_network {
                "[x]"
            } else {
                "[ ]"
            };
            lines.push(plain(
                format!("{mark} {}", app.locale.text("tui-exclude-network")),
                theme,
                width,
            ));
            for device in app.snapshot.devices.iter().take(6) {
                lines.push(plain(
                    format!(
                        "  {} ({})",
                        display_path(&device.mount_path),
                        escape_display(&device.class)
                    ),
                    theme,
                    width,
                ));
            }
        }
        WizardStep::Analyze => {
            let mark = if app.wizard.metadata_only {
                "[x]"
            } else {
                "[ ]"
            };
            lines.push(plain(
                format!("{mark} {}", app.locale.text("tui-metadata-only")),
                theme,
                width,
            ));
        }
        WizardStep::Archives => {
            lines.push(plain(
                format!(
                    "{}: {}",
                    app.locale.text("tui-archives"),
                    app.wizard.archives
                ),
                theme,
                width,
            ));
            lines.push(plain(app.locale.text("tui-archives-later"), theme, width));
        }
        WizardStep::Content => {
            let sys = if app.wizard.include_system {
                "[x]"
            } else {
                "[ ]"
            };
            let app_mark = if app.wizard.include_application {
                "[x]"
            } else {
                "[ ]"
            };
            lines.push(plain(
                format!("{sys} {}", app.locale.text("tui-include-system")),
                theme,
                width,
            ));
            lines.push(plain(
                format!("{app_mark} {}", app.locale.text("tui-include-app")),
                theme,
                width,
            ));
        }
        WizardStep::Live => {
            lines.push(plain(app.locale.text("tui-live-unavailable"), theme, width));
        }
        WizardStep::Summary => {
            lines.push(plain(
                format!(
                    "{} {}",
                    app.locale.text("tui-folder"),
                    display_path(&app.wizard.folder)
                ),
                theme,
                width,
            ));
            lines.push(plain(app.locale.text("tui-summary-run"), theme, width));
        }
    }
}

fn progress_lines(app: &App, theme: &Theme, width: usize, lines: &mut Vec<Line<'static>>) {
    let progress = &app.snapshot.progress;
    let files = match progress.files_total {
        Some(total) => format!(
            "{}/{}",
            format_u64(app, progress.files_done),
            format_u64(app, total)
        ),
        None => format_u64(app, progress.files_done),
    };
    lines.push(plain(
        app.locale
            .text_args("tui-progress-files", &[("files", files)]),
        theme,
        width,
    ));
    lines.push(plain(
        app.locale.text_args(
            "tui-progress-bytes",
            &[("bytes", format_u64(app, progress.bytes_done))],
        ),
        theme,
        width,
    ));
    let speed = progress
        .bytes_per_second
        .map(|value| format_decimal(app.locale.language(), value, 0))
        .unwrap_or_else(|| "-".to_string());
    lines.push(plain(
        app.locale
            .text_args("tui-progress-speed", &[("speed", speed)]),
        theme,
        width,
    ));
    let left = match (progress.stage.as_str(), progress.seconds_left) {
        ("listing", _) | (_, None) => app.locale.text("tui-progress-eta-unknown"),
        (_, Some(seconds)) => app
            .locale
            .text_args("tui-progress-eta", &[("seconds", format_u64(app, seconds))]),
    };
    lines.push(plain(left, theme, width));
    if let Some(current) = &progress.current_file {
        lines.push(plain(
            app.locale
                .text_args("tui-progress-current", &[("path", display_path(current))]),
            theme,
            width,
        ));
    }
    for (device, seconds) in &progress.waiting {
        lines.push(plain(
            app.locale.text_args(
                "waiting-for-device",
                &[
                    ("device", escape_display(device)),
                    ("seconds", format_u64(app, *seconds)),
                ],
            ),
            theme,
            width,
        ));
    }
    if progress.paused {
        lines.push(plain(app.locale.text("tui-paused"), theme, width));
    }
    if progress.files_failed > 0 || !progress.errors.is_empty() {
        lines.push(Line::from(Span::styled(
            clip(
                &app.locale.text_args(
                    "tui-progress-errors",
                    &[("count", format_u64(app, progress.files_failed))],
                ),
                width,
            ),
            theme.error,
        )));
    }
    if let Some(stuck) = &progress.stuck {
        lines.push(plain(
            app.locale.text_args(
                "tui-stuck-prompt",
                &[
                    ("device", escape_display(&stuck.device)),
                    ("seconds", format_u64(app, stuck.waited_seconds)),
                ],
            ),
            theme,
            width,
        ));
        lines.push(plain(
            format!(
                "1 {}  2 {}  3 {}",
                app.locale.text("stuck-keep-waiting"),
                app.locale.text("stuck-skip-file"),
                app.locale.text("stuck-skip-device")
            ),
            theme,
            width,
        ));
    }
}

fn stats_lines(app: &App, theme: &Theme, width: usize, lines: &mut Vec<Line<'static>>) {
    if app.snapshot.busy && app.snapshot.stats.is_none() {
        lines.push(plain(app.locale.text("stats-progress"), theme, width));
        return;
    }
    let Some(stats) = &app.snapshot.stats else {
        lines.push(plain(app.locale.text("tui-stats-empty"), theme, width));
        return;
    };
    lines.push(plain(
        app.locale.text_args(
            "stats-totals",
            &[
                ("files", format_i64(app, stats.files)),
                ("bytes", format_i64(app, stats.bytes)),
                ("allocated", format_i64(app, stats.allocated)),
            ],
        ),
        theme,
        width,
    ));
    for bucket in stats.mime.iter().take(4) {
        lines.push(plain(
            app.locale.text_args(
                "stats-breakdown-line",
                &[
                    ("name", escape_display(&bucket.name)),
                    ("files", format_i64(app, bucket.files)),
                    ("bytes", format_i64(app, bucket.bytes)),
                ],
            ),
            theme,
            width,
        ));
    }
    lines.push(plain(
        app.locale.text_args(
            "stats-duplicates",
            &[("bytes", format_i64(app, stats.duplicate_savings_bytes))],
        ),
        theme,
        width,
    ));
    lines.push(plain(
        app.locale.text_args(
            "stats-compression",
            &[("bytes", format_i64(app, stats.compression_savings_bytes))],
        ),
        theme,
        width,
    ));
    lines.push(plain(
        app.locale.text_args(
            "stats-coverage",
            &[
                ("analyzed", format_i64(app, stats.analyzed)),
                ("pending", format_i64(app, stats.pending)),
                ("skipped", format_i64(app, stats.skipped)),
                ("failed", format_i64(app, stats.failed)),
            ],
        ),
        theme,
        width,
    ));
}

fn plan_lines(app: &App, theme: &Theme, width: usize, lines: &mut Vec<Line<'static>>) {
    if app.snapshot.plans.is_empty() {
        lines.push(plain(app.locale.text("tui-plan-empty"), theme, width));
        return;
    }
    for (index, line) in app.snapshot.plans.iter().take(8).enumerate() {
        let marker = if index == app.plan_index { ">" } else { " " };
        let style = if index == app.plan_index {
            theme.selected
        } else {
            theme.text
        };
        lines.push(Line::from(Span::styled(
            clip(
                &format!(
                    "{marker} {}  {}  {}",
                    escape_display(&line.id),
                    escape_display(&line.kind),
                    escape_display(&line.state)
                ),
                width,
            ),
            style,
        )));
    }
    if let Some(plan) = &app.snapshot.plan {
        lines.push(plain(
            app.locale.text_args(
                "tui-plan-digest",
                &[
                    ("digest", plan.digest.clone()),
                    (
                        "approved",
                        if plan.approved {
                            app.locale.text("yes")
                        } else {
                            app.locale.text("no")
                        },
                    ),
                ],
            ),
            theme,
            width,
        ));
        for change in plan.changes.iter().take(6) {
            lines.push(plain(change.clone(), theme, width));
        }
        lines.push(plain(app.locale.text("tui-plan-approve"), theme, width));
    }
}

fn history_lines(app: &App, theme: &Theme, width: usize, lines: &mut Vec<Line<'static>>) {
    if app.history_open
        && let Some(detail) = &app.snapshot.history_show
    {
        lines.push(plain(
            app.locale.text_args(
                "history-show-header",
                &[
                    ("id", detail.id.to_string()),
                    ("command", detail.command.clone()),
                ],
            ),
            theme,
            width,
        ));
        lines.push(plain(
            app.locale.text_args(
                "tui-history-undone",
                &[
                    ("undone", detail.files_undone.to_string()),
                    ("changed", detail.files_changed.to_string()),
                ],
            ),
            theme,
            width,
        ));
        if let Some(plan_id) = &detail.undo_plan_id {
            lines.push(plain(
                app.locale
                    .text_args("tui-history-undo-plan", &[("id", plan_id.clone())]),
                theme,
                width,
            ));
        }
        for file in detail.files.iter().take(8) {
            lines.push(plain(
                app.locale.text_args(
                    "tui-history-file",
                    &[
                        ("kind", file.kind.clone()),
                        ("path", escape_display(&file.path)),
                        ("undo", file.undo_state.clone()),
                    ],
                ),
                theme,
                width,
            ));
        }
        return;
    }
    if app.snapshot.history.is_empty() {
        lines.push(plain(app.locale.text("history-empty"), theme, width));
        return;
    }
    for (index, line) in app.snapshot.history.iter().take(12).enumerate() {
        let marker = if index == app.history_index { ">" } else { " " };
        let style = if index == app.history_index {
            theme.selected
        } else {
            theme.text
        };
        lines.push(Line::from(Span::styled(
            clip(
                &format!(
                    "{marker} {}  {}  {}",
                    line.id,
                    escape_display(&line.command),
                    escape_display(&line.status)
                ),
                width,
            ),
            style,
        )));
    }
}

fn home_label(app: &App, item: HomeItem) -> String {
    match item {
        HomeItem::Catalog => app.locale.text("tui-catalog"),
        HomeItem::Deduplicate => app.locale.text("tui-deduplicate"),
        HomeItem::Organize => app.locale.text("tui-organize"),
        HomeItem::Consolidate => app.locale.text("tui-consolidate"),
        HomeItem::Stats => app.locale.text("tui-stats"),
        HomeItem::History => app.locale.text("tui-history"),
        HomeItem::Plan => app.locale.text("tui-plan"),
    }
}

fn format_u64(app: &App, value: u64) -> String {
    format_integer(
        app.locale.language(),
        i64::try_from(value).unwrap_or(i64::MAX),
    )
}

fn format_i64(app: &App, value: i64) -> String {
    format_integer(app.locale.language(), value)
}

fn dedupe_wizard_lines(app: &App, theme: &Theme, width: usize, lines: &mut Vec<Line<'static>>) {
    match app.dedupe_step {
        DedupeStep::Folders => {
            lines.push(plain(app.locale.text("tui-dedupe-folders"), theme, width));
            lines.push(plain(
                format!("{} {}", app.locale.text("tui-folder"), app.dedupe.folder),
                theme,
                width,
            ));
        }
        DedupeStep::Mode => {
            lines.push(plain(app.locale.text("tui-dedupe-mode"), theme, width));
            let mark = if app.dedupe.near { "[x]" } else { "[ ]" };
            lines.push(plain(
                format!("{mark} {}", app.locale.text("tui-dedupe-near")),
                theme,
                width,
            ));
        }
        DedupeStep::Types => {
            lines.push(plain(app.locale.text("tui-dedupe-types"), theme, width));
            lines.push(plain(
                if app.dedupe.types.is_empty() {
                    app.locale.text("tui-dedupe-types-all")
                } else {
                    app.dedupe.types.clone()
                },
                theme,
                width,
            ));
        }
        DedupeStep::Removal => {
            lines.push(plain(app.locale.text("tui-dedupe-removal"), theme, width));
            lines.push(plain(
                format!(
                    "{}: {}",
                    app.locale.text("tui-dedupe-remove"),
                    app.dedupe.removal
                ),
                theme,
                width,
            ));
            let mark = if app.dedupe.allow_application {
                "[x]"
            } else {
                "[ ]"
            };
            lines.push(plain(
                format!("{mark} {}", app.locale.text("tui-include-app")),
                theme,
                width,
            ));
        }
        DedupeStep::Summary => {
            lines.push(plain(app.locale.text("tui-dedupe-summary"), theme, width));
            lines.push(plain(
                format!("{} {}", app.locale.text("tui-folder"), app.dedupe.folder),
                theme,
                width,
            ));
        }
    }
}

fn organize_wizard_lines(app: &App, theme: &Theme, width: usize, lines: &mut Vec<Line<'static>>) {
    match app.organize_step {
        OrganizeStep::Folders => {
            lines.push(plain(app.locale.text("tui-organize-folders"), theme, width));
            lines.push(plain(
                format!("{} {}", app.locale.text("tui-folder"), app.organize.folder),
                theme,
                width,
            ));
        }
        OrganizeStep::Scheme => {
            lines.push(plain(app.locale.text("tui-organize-scheme"), theme, width));
            lines.push(plain(
                format!(
                    "{}: {}",
                    app.locale.text("tui-organize-scheme-name"),
                    app.organize.scheme
                ),
                theme,
                width,
            ));
        }
        OrganizeStep::Clash => {
            lines.push(plain(app.locale.text("tui-organize-clash"), theme, width));
            lines.push(plain(app.organize.clash.clone(), theme, width));
        }
        OrganizeStep::Destination => {
            lines.push(plain(app.locale.text("tui-organize-into"), theme, width));
            lines.push(plain(
                if app.organize.into.is_empty() {
                    app.organize.folder.clone()
                } else {
                    app.organize.into.clone()
                },
                theme,
                width,
            ));
            let mark = if app.organize.allow_cross_volume {
                "[x]"
            } else {
                "[ ]"
            };
            lines.push(plain(
                format!("{mark} {}", app.locale.text("tui-organize-cross")),
                theme,
                width,
            ));
        }
        OrganizeStep::Summary => {
            lines.push(plain(app.locale.text("tui-organize-summary"), theme, width));
            lines.push(plain(
                format!("{} {}", app.locale.text("tui-folder"), app.organize.folder),
                theme,
                width,
            ));
            lines.push(plain(
                format!(
                    "{}: {}",
                    app.locale.text("tui-organize-scheme-name"),
                    app.organize.scheme
                ),
                theme,
                width,
            ));
        }
    }
}

fn organize_review_lines(app: &App, theme: &Theme, width: usize, lines: &mut Vec<Line<'static>>) {
    let Some(plan) = app.snapshot.organize.as_ref() else {
        lines.push(plain(app.locale.text("tui-organize-empty"), theme, width));
        return;
    };
    lines.push(plain(
        app.locale.text_args(
            "tui-organize-review",
            &[
                ("moves", plan.moves.len().to_string()),
                ("left", plan.left.len().to_string()),
            ],
        ),
        theme,
        width,
    ));
    for item in plan.moves.iter().take(8) {
        lines.push(plain(
            format!("{} -> {}", display_path(&item.from), display_path(&item.to)),
            theme,
            width,
        ));
    }
    for warning in plan.warnings.iter().take(3) {
        lines.push(plain(
            format!("! {}", escape_display(warning)),
            theme,
            width,
        ));
    }
    if plan.approved {
        lines.push(plain(app.locale.text("tui-dedupe-approved"), theme, width));
    }
}

fn dedupe_review_lines(app: &App, theme: &Theme, width: usize, lines: &mut Vec<Line<'static>>) {
    let Some(plan) = app.snapshot.dedupe.as_ref() else {
        lines.push(plain(app.locale.text("tui-dedupe-empty"), theme, width));
        return;
    };
    lines.push(plain(
        app.locale.text_args(
            "tui-dedupe-review",
            &[
                ("sets", plan.sets.len().to_string()),
                ("removals", plan.removals.to_string()),
            ],
        ),
        theme,
        width,
    ));
    if plan.sets.is_empty() {
        lines.push(plain(app.locale.text("tui-dedupe-none"), theme, width));
    }
    for (index, set) in plan.sets.iter().enumerate() {
        let marker = if index == app.dedupe_index { ">" } else { " " };
        lines.push(plain(
            format!(
                "{marker} {}  {}  {}",
                set.title,
                set.copies,
                app.locale.text(&set.reason)
            ),
            theme,
            width,
        ));
        if index == app.dedupe_index {
            for (name_index, name) in set.names.iter().enumerate() {
                let keep = set.kept.get(name_index).copied().unwrap_or(false);
                let action = if keep {
                    app.locale.text("dedupe-keep")
                } else {
                    app.locale.text("dedupe-remove")
                };
                lines.push(plain(format!("  {action} {name}"), theme, width));
            }
            for line in &set.preview {
                lines.push(plain(format!("  {line}"), theme, width));
            }
        }
    }
    if plan.approved {
        lines.push(plain(app.locale.text("tui-dedupe-approved"), theme, width));
    } else {
        lines.push(plain(app.locale.text("tui-plan-approve"), theme, width));
    }
}

fn plain(text: String, theme: &Theme, width: usize) -> Line<'static> {
    Line::from(Span::styled(
        clip(&escape_display(&text), width),
        theme.text,
    ))
}

#[allow(dead_code)]
fn _area(_: Rect) {}
