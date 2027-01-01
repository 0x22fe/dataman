//! TUI state machine. Input updates this state; drawing reads it.

use dataman_locale::Locale;

use crate::backend::{
    UiBackend, UiBusy, UiCatalogRequest, UiCommand, UiDedupeRequest, UiOrganizeRequest, UiSnapshot,
    UiStuckChoice,
};

/// Home menu entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeItem {
    /// Catalog wizard.
    Catalog,
    /// Deduplicate wizard.
    Deduplicate,
    /// Organize wizard.
    Organize,
    /// Consolidate, not built yet.
    Consolidate,
    /// Stats screen.
    Stats,
    /// History list.
    History,
    /// Saved plans.
    Plan,
}

impl HomeItem {
    /// All home entries, in order.
    #[must_use]
    pub const fn all() -> [Self; 7] {
        [
            Self::Catalog,
            Self::Deduplicate,
            Self::Organize,
            Self::Consolidate,
            Self::Stats,
            Self::History,
            Self::Plan,
        ]
    }

    /// True when this entry is not built yet.
    #[must_use]
    pub const fn unavailable(self) -> bool {
        matches!(self, Self::Consolidate)
    }
}

/// Catalog wizard steps from the plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WizardStep {
    /// Folders.
    Folders,
    /// Devices and excluded classes.
    Devices,
    /// What to analyze.
    Analyze,
    /// Archives.
    Archives,
    /// System and app content.
    Content,
    /// Live mode.
    Live,
    /// Summary.
    Summary,
}

impl WizardStep {
    /// Step number stored with wizard answers.
    #[must_use]
    pub const fn index(self) -> i64 {
        match self {
            Self::Folders => 0,
            Self::Devices => 1,
            Self::Analyze => 2,
            Self::Archives => 3,
            Self::Content => 4,
            Self::Live => 5,
            Self::Summary => 6,
        }
    }

    /// Next step.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Folders => Self::Devices,
            Self::Devices => Self::Analyze,
            Self::Analyze => Self::Archives,
            Self::Archives => Self::Content,
            Self::Content => Self::Live,
            Self::Live | Self::Summary => Self::Summary,
        }
    }

    /// Previous step.
    #[must_use]
    pub const fn prev(self) -> Self {
        match self {
            Self::Folders | Self::Devices => Self::Folders,
            Self::Analyze => Self::Devices,
            Self::Archives => Self::Analyze,
            Self::Content => Self::Archives,
            Self::Live => Self::Content,
            Self::Summary => Self::Live,
        }
    }
}

/// Deduplicate wizard steps. Near-duplicates land in PR 13.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DedupeStep {
    /// Folders.
    Folders,
    /// Exact copies only.
    Mode,
    /// MIME types.
    Types,
    /// Trash or delete.
    Removal,
    /// Summary.
    Summary,
}

impl DedupeStep {
    /// Next step.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Folders => Self::Mode,
            Self::Mode => Self::Types,
            Self::Types => Self::Removal,
            Self::Removal | Self::Summary => Self::Summary,
        }
    }

    /// Previous step.
    #[must_use]
    pub const fn prev(self) -> Self {
        match self {
            Self::Folders | Self::Mode => Self::Folders,
            Self::Types => Self::Mode,
            Self::Removal => Self::Types,
            Self::Summary => Self::Removal,
        }
    }
}

/// Organize wizard steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrganizeStep {
    /// Folders.
    Folders,
    /// Scheme.
    Scheme,
    /// Clash style.
    Clash,
    /// Destination.
    Destination,
    /// Summary.
    Summary,
}

impl OrganizeStep {
    /// Next step.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Folders => Self::Scheme,
            Self::Scheme => Self::Clash,
            Self::Clash => Self::Destination,
            Self::Destination | Self::Summary => Self::Summary,
        }
    }

    /// Previous step.
    #[must_use]
    pub const fn prev(self) -> Self {
        match self {
            Self::Folders | Self::Scheme => Self::Folders,
            Self::Clash => Self::Scheme,
            Self::Destination => Self::Clash,
            Self::Summary => Self::Destination,
        }
    }
}

/// Organize wizard answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrganizeAnswers {
    /// Folder to organize.
    pub folder: String,
    /// Scheme name.
    pub scheme: String,
    /// Clash style.
    pub clash: String,
    /// Destination folder.
    pub into: String,
    /// Allow copy across volumes.
    pub allow_cross_volume: bool,
}

impl Default for OrganizeAnswers {
    fn default() -> Self {
        Self {
            folder: ".".to_string(),
            scheme: "os".to_string(),
            clash: "number".to_string(),
            into: String::new(),
            allow_cross_volume: false,
        }
    }
}

/// Screen currently shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    /// Offer to resume unfinished work.
    Resume,
    /// Home menu.
    Home,
    /// Feature not built yet.
    Unavailable,
    /// Catalog wizard.
    Wizard,
    /// Deduplicate wizard.
    DedupeWizard,
    /// Deduplicate review.
    DedupeReview,
    /// Organize wizard.
    OrganizeWizard,
    /// Organize review.
    OrganizeReview,
    /// Catalog progress.
    Progress,
    /// Stats.
    Stats,
    /// History list.
    History,
    /// Saved plans.
    Plan,
    /// Help overlay.
    Help,
}

/// Wizard answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WizardAnswers {
    /// Folder text.
    pub folder: String,
    /// Exclude network and cloud.
    pub exclude_network: bool,
    /// Metadata only.
    pub metadata_only: bool,
    /// Archives: off, user, all.
    pub archives: String,
    /// Include system content.
    pub include_system: bool,
    /// Include application content.
    pub include_application: bool,
}

/// Deduplicate wizard answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DedupeAnswers {
    /// Folder text.
    pub folder: String,
    /// MIME types text.
    pub types: String,
    /// trash or delete.
    pub removal: String,
    /// Allow application files.
    pub allow_application: bool,
    /// Also find near-duplicates.
    pub near: bool,
}

impl Default for DedupeAnswers {
    fn default() -> Self {
        Self {
            folder: ".".to_string(),
            types: String::new(),
            removal: "trash".to_string(),
            allow_application: false,
            near: false,
        }
    }
}

impl Default for WizardAnswers {
    fn default() -> Self {
        Self {
            folder: ".".to_string(),
            exclude_network: true,
            metadata_only: false,
            archives: "off".to_string(),
            include_system: true,
            include_application: true,
        }
    }
}

/// Whole TUI state.
pub struct App {
    /// Current screen.
    pub screen: Screen,
    /// Screen to restore after help.
    pub help_from: Screen,
    /// Home selection.
    pub home_index: usize,
    /// Wizard step.
    pub wizard_step: WizardStep,
    /// Wizard answers.
    pub wizard: WizardAnswers,
    /// Deduplicate wizard step.
    pub dedupe_step: DedupeStep,
    /// Deduplicate answers.
    pub dedupe: DedupeAnswers,
    /// Organize wizard step.
    pub organize_step: OrganizeStep,
    /// Organize answers.
    pub organize: OrganizeAnswers,
    /// Review cursor.
    pub dedupe_index: usize,
    /// Device list cursor.
    pub device_index: usize,
    /// History cursor.
    pub history_index: usize,
    /// True when history detail is open.
    pub history_open: bool,
    /// Plan cursor.
    pub plan_index: usize,
    /// Latest host snapshot.
    pub snapshot: UiSnapshot,
    /// Status line, such as busy.
    pub status: String,
    /// True when the user asked to quit.
    pub quit: bool,
    /// Last drawn key, used by the stall test.
    pub last_key: String,
    /// Locale.
    pub locale: Locale,
}

impl App {
    /// Start on home, or on the resume offer when unfinished work exists.
    #[must_use]
    pub fn new(locale: Locale) -> Self {
        Self {
            screen: Screen::Home,
            help_from: Screen::Home,
            home_index: 0,
            wizard_step: WizardStep::Folders,
            wizard: WizardAnswers::default(),
            dedupe_step: DedupeStep::Folders,
            dedupe: DedupeAnswers::default(),
            organize_step: OrganizeStep::Folders,
            organize: OrganizeAnswers::default(),
            dedupe_index: 0,
            device_index: 0,
            history_index: 0,
            history_open: false,
            plan_index: 0,
            snapshot: UiSnapshot::default(),
            status: String::new(),
            quit: false,
            last_key: String::new(),
            locale,
        }
    }

    /// Pull the latest host snapshot. Never waits.
    pub fn poll(&mut self, backend: &dyn UiBackend) {
        self.snapshot = backend.snapshot();
        if self.screen == Screen::Home
            && self.snapshot.home.as_ref().is_some_and(|home| {
                home.unfinished_catalog
                    || home.unfinished_wizard
                    || !home.unfinished_plans.is_empty()
            })
            && self.status != "resume-seen"
        {
            self.screen = Screen::Resume;
        }
        if self.screen == Screen::Progress
            && !self.snapshot.catalog_running
            && (self.snapshot.catalog_finished
                || self.snapshot.progress.stage == "done"
                || self.snapshot.error.is_some())
        {
            self.status = self.locale.text("tui-catalog-done");
        }
        if self.screen == Screen::DedupeWizard
            && !self.snapshot.busy
            && self.snapshot.dedupe.is_some()
        {
            self.screen = Screen::DedupeReview;
        }
        if self.screen == Screen::OrganizeWizard
            && !self.snapshot.busy
            && self.snapshot.organize.is_some()
        {
            self.screen = Screen::OrganizeReview;
        }
    }

    /// Handle a key name such as `down`, `enter`, `esc`, `?`.
    pub fn on_key(&mut self, key: &str, backend: &dyn UiBackend) {
        self.last_key = key.to_string();
        if key == "?" {
            if self.screen == Screen::Help {
                self.screen = self.help_from;
            } else {
                self.help_from = self.screen;
                self.screen = Screen::Help;
            }
            return;
        }
        match self.screen {
            Screen::Help => {
                if key == "esc" || key == "enter" {
                    self.screen = self.help_from;
                }
            }
            Screen::Resume => self.on_resume(key, backend),
            Screen::Home => self.on_home(key, backend),
            Screen::Unavailable => {
                if key == "esc" || key == "enter" {
                    self.screen = Screen::Home;
                }
            }
            Screen::Wizard => self.on_wizard(key, backend),
            Screen::DedupeWizard => self.on_dedupe_wizard(key, backend),
            Screen::DedupeReview => self.on_dedupe_review(key, backend),
            Screen::OrganizeWizard => self.on_organize_wizard(key, backend),
            Screen::OrganizeReview => self.on_organize_review(key, backend),
            Screen::Progress => self.on_progress(key, backend),
            Screen::Stats | Screen::History | Screen::Plan => {
                if self.screen == Screen::History {
                    self.on_history(key, backend);
                } else if key == "esc" {
                    self.screen = Screen::Home;
                    self.send(backend, UiCommand::LoadHome);
                } else if self.screen == Screen::Plan {
                    if key == "down" {
                        self.plan_index = self.plan_index.saturating_add(1);
                        self.show_selected_plan(backend);
                    } else if key == "up" {
                        self.plan_index = self.plan_index.saturating_sub(1);
                        self.show_selected_plan(backend);
                    } else if (key == "a" || key == "enter")
                        && let Some(plan) = self.snapshot.plans.get(self.plan_index)
                    {
                        self.send(
                            backend,
                            UiCommand::ApprovePlan {
                                id: plan.id.clone(),
                            },
                        );
                    }
                }
            }
        }
    }

    fn on_resume(&mut self, key: &str, backend: &dyn UiBackend) {
        if key == "y" || key == "enter" || key == "o" || key == "s" {
            self.status = "resume-seen".to_string();
            if self
                .snapshot
                .home
                .as_ref()
                .is_some_and(|home| home.unfinished_catalog)
            {
                self.start_catalog(backend, true);
            } else if self
                .snapshot
                .home
                .as_ref()
                .is_some_and(|home| home.unfinished_wizard)
            {
                self.restore_wizard();
                self.screen = Screen::Wizard;
                self.send(backend, UiCommand::LoadDevices);
            } else {
                self.screen = Screen::Plan;
                self.send(backend, UiCommand::LoadPlans);
            }
        } else if key == "n" || key == "esc" {
            self.status = "resume-seen".to_string();
            self.screen = Screen::Home;
        }
    }

    fn on_home(&mut self, key: &str, backend: &dyn UiBackend) {
        let items = HomeItem::all();
        if key == "down" || key == "j" {
            self.home_index = (self.home_index + 1) % items.len();
        } else if key == "up" || key == "k" {
            self.home_index = (self.home_index + items.len() - 1) % items.len();
        } else if key == "esc" || key == "q" {
            backend.cancel_now();
            self.quit = true;
        } else if key == "enter" {
            match items[self.home_index] {
                HomeItem::Catalog => {
                    self.screen = Screen::Wizard;
                    self.wizard_step = WizardStep::Folders;
                    self.send(backend, UiCommand::LoadDevices);
                }
                HomeItem::Stats => {
                    self.screen = Screen::Stats;
                    self.send(backend, UiCommand::LoadStats);
                }
                HomeItem::History => {
                    self.screen = Screen::History;
                    self.history_open = false;
                    self.send(backend, UiCommand::LoadHistory);
                }
                HomeItem::Plan => {
                    self.screen = Screen::Plan;
                    self.send(backend, UiCommand::LoadPlans);
                }
                HomeItem::Deduplicate => {
                    self.screen = Screen::DedupeWizard;
                    self.dedupe_step = DedupeStep::Folders;
                }
                HomeItem::Organize => {
                    self.screen = Screen::OrganizeWizard;
                    self.organize_step = OrganizeStep::Folders;
                }
                HomeItem::Consolidate => {
                    self.screen = Screen::Unavailable;
                }
            }
        }
    }

    fn on_history(&mut self, key: &str, backend: &dyn UiBackend) {
        if key == "esc" {
            if self.history_open {
                self.history_open = false;
            } else {
                self.screen = Screen::Home;
                self.send(backend, UiCommand::LoadHome);
            }
            return;
        }
        if self.history_open {
            if (key == "u" || key == "U")
                && let Some(id) = self.snapshot.history_show.as_ref().map(|detail| detail.id)
            {
                self.send(backend, UiCommand::CreateUndoPlan { id });
            }
            return;
        }
        if key == "down" {
            self.history_index = self.history_index.saturating_add(1);
        } else if key == "up" {
            self.history_index = self.history_index.saturating_sub(1);
        } else if key == "enter"
            && let Some(id) = self
                .snapshot
                .history
                .get(self.history_index)
                .map(|line| line.id)
        {
            self.history_open = true;
            self.send(backend, UiCommand::ShowHistory { id });
        } else if (key == "u" || key == "U")
            && let Some(id) = self
                .snapshot
                .history
                .get(self.history_index)
                .map(|line| line.id)
        {
            self.history_open = true;
            self.send(backend, UiCommand::ShowHistory { id });
            self.send(backend, UiCommand::CreateUndoPlan { id });
        }
    }

    fn on_wizard(&mut self, key: &str, backend: &dyn UiBackend) {
        if key == "esc" {
            if self.wizard_step == WizardStep::Folders {
                self.screen = Screen::Home;
            } else {
                self.wizard_step = self.wizard_step.prev();
            }
            return;
        }
        match self.wizard_step {
            WizardStep::Folders => {
                if key == "backspace" {
                    self.wizard.folder.pop();
                } else if key == "enter" {
                    self.advance_wizard(backend);
                } else if key.len() == 1 {
                    self.wizard.folder.push_str(key);
                }
            }
            WizardStep::Devices => {
                if key == "space" {
                    self.wizard.exclude_network = !self.wizard.exclude_network;
                } else if key == "enter" {
                    self.advance_wizard(backend);
                } else if key == "down" {
                    self.device_index = self.device_index.saturating_add(1);
                } else if key == "up" {
                    self.device_index = self.device_index.saturating_sub(1);
                }
            }
            WizardStep::Analyze => {
                if key == "space" {
                    self.wizard.metadata_only = !self.wizard.metadata_only;
                } else if key == "enter" {
                    self.advance_wizard(backend);
                }
            }
            WizardStep::Archives => {
                if key == "space" || key == "right" {
                    self.wizard.archives = match self.wizard.archives.as_str() {
                        "off" => "user".to_string(),
                        "user" => "all".to_string(),
                        _ => "off".to_string(),
                    };
                } else if key == "enter" {
                    self.advance_wizard(backend);
                }
            }
            WizardStep::Content => {
                if key == "space" {
                    self.wizard.include_system = !self.wizard.include_system;
                } else if key == "a" {
                    self.wizard.include_application = !self.wizard.include_application;
                } else if key == "enter" {
                    self.advance_wizard(backend);
                }
            }
            WizardStep::Live => {
                if key == "enter" {
                    self.advance_wizard(backend);
                }
            }
            WizardStep::Summary => {
                if key == "enter" {
                    self.start_catalog(backend, false);
                }
            }
        }
    }

    fn on_dedupe_wizard(&mut self, key: &str, backend: &dyn UiBackend) {
        if key == "esc" {
            if self.dedupe_step == DedupeStep::Folders {
                self.screen = Screen::Home;
            } else {
                self.dedupe_step = self.dedupe_step.prev();
            }
            return;
        }
        match self.dedupe_step {
            DedupeStep::Folders => {
                if key == "backspace" {
                    self.dedupe.folder.pop();
                } else if key == "enter" {
                    self.dedupe_step = self.dedupe_step.next();
                } else if key.len() == 1 {
                    self.dedupe.folder.push_str(key);
                }
            }
            DedupeStep::Mode => {
                if key == "space" {
                    self.dedupe.near = !self.dedupe.near;
                } else if key == "enter" {
                    self.dedupe_step = self.dedupe_step.next();
                }
            }
            DedupeStep::Types => {
                if key == "backspace" {
                    self.dedupe.types.pop();
                } else if key == "enter" {
                    self.dedupe_step = self.dedupe_step.next();
                } else if key.len() == 1 {
                    self.dedupe.types.push_str(key);
                }
            }
            DedupeStep::Removal => {
                if key == "space" {
                    self.dedupe.removal = if self.dedupe.removal == "trash" {
                        "delete".to_string()
                    } else {
                        "trash".to_string()
                    };
                } else if key == "a" {
                    self.dedupe.allow_application = !self.dedupe.allow_application;
                } else if key == "enter" {
                    self.dedupe_step = self.dedupe_step.next();
                }
            }
            DedupeStep::Summary => {
                if key == "enter" {
                    let types = self
                        .dedupe
                        .types
                        .split(',')
                        .map(str::trim)
                        .filter(|value| !value.is_empty())
                        .map(ToOwned::to_owned)
                        .collect();
                    self.send(
                        backend,
                        UiCommand::StartDedupe(UiDedupeRequest {
                            roots: vec![self.dedupe.folder.clone()],
                            types,
                            removal: self.dedupe.removal.clone(),
                            allow_application: self.dedupe.allow_application,
                            near: self.dedupe.near,
                        }),
                    );
                }
            }
        }
    }

    fn on_dedupe_review(&mut self, key: &str, backend: &dyn UiBackend) {
        if key == "esc" {
            self.screen = Screen::Home;
            return;
        }
        if key == "down" {
            self.dedupe_index = self.dedupe_index.saturating_add(1);
        } else if key == "up" {
            self.dedupe_index = self.dedupe_index.saturating_sub(1);
        } else if key == "a" || key == "enter" {
            if let Some(plan) = self.snapshot.dedupe.as_ref() {
                self.send(
                    backend,
                    UiCommand::ApprovePlan {
                        id: plan.id.clone(),
                    },
                );
            }
        } else if key == "p" {
            if let Some(plan) = self.snapshot.dedupe.as_ref()
                && let Some(set) = plan.sets.get(self.dedupe_index)
            {
                let keeper = set
                    .names
                    .iter()
                    .zip(set.kept.iter())
                    .find(|(_, keep)| **keep)
                    .map(|(name, _)| name.clone())
                    .or_else(|| set.names.first().cloned());
                let original = set
                    .names
                    .iter()
                    .zip(set.kept.iter())
                    .find(|(_, keep)| !**keep)
                    .map(|(name, _)| name.clone())
                    .or_else(|| {
                        set.names
                            .iter()
                            .find(|name| keeper.as_ref() != Some(*name))
                            .cloned()
                    });
                if let (Some(original), Some(keeper)) = (original, keeper) {
                    self.send(backend, UiCommand::StartPatch { original, keeper });
                }
            }
        } else if key == "c" {
            if let Some(plan) = self.snapshot.plan.as_ref() {
                self.send(
                    backend,
                    UiCommand::CommitPlan {
                        id: plan.id.clone(),
                        digest: plan.digest.clone(),
                    },
                );
            } else if let Some(dedupe) = self.snapshot.dedupe.as_ref() {
                self.send(
                    backend,
                    UiCommand::CommitPlan {
                        id: dedupe.id.clone(),
                        digest: dedupe.digest.clone(),
                    },
                );
            }
        }
    }

    fn on_organize_wizard(&mut self, key: &str, backend: &dyn UiBackend) {
        if key == "esc" {
            if self.organize_step == OrganizeStep::Folders {
                self.screen = Screen::Home;
            } else {
                self.organize_step = self.organize_step.prev();
            }
            return;
        }
        match self.organize_step {
            OrganizeStep::Folders => {
                if key == "backspace" {
                    self.organize.folder.pop();
                } else if key == "enter" {
                    self.organize_step = self.organize_step.next();
                } else if key.len() == 1 {
                    self.organize.folder.push_str(key);
                }
            }
            OrganizeStep::Scheme => {
                if key == "space" {
                    self.organize.scheme = if self.organize.scheme == "os" {
                        "topic".to_string()
                    } else {
                        "os".to_string()
                    };
                } else if key == "enter" {
                    self.organize_step = self.organize_step.next();
                }
            }
            OrganizeStep::Clash => {
                if key == "space" {
                    self.organize.clash = next_clash(&self.organize.clash);
                } else if key == "enter" {
                    self.organize_step = self.organize_step.next();
                }
            }
            OrganizeStep::Destination => {
                if key == "backspace" {
                    self.organize.into.pop();
                } else if key == "space" {
                    self.organize.allow_cross_volume = !self.organize.allow_cross_volume;
                } else if key == "enter" {
                    self.organize_step = self.organize_step.next();
                } else if key.len() == 1 {
                    self.organize.into.push_str(key);
                }
            }
            OrganizeStep::Summary => {
                if key == "enter" {
                    self.send(
                        backend,
                        UiCommand::StartOrganize(UiOrganizeRequest {
                            roots: vec![self.organize.folder.clone()],
                            scheme: self.organize.scheme.clone(),
                            into: self.organize.into.clone(),
                            clash: self.organize.clash.clone(),
                            allow_cross_volume: self.organize.allow_cross_volume,
                            language: self.locale.language().as_str().to_string(),
                        }),
                    );
                }
            }
        }
    }

    fn on_organize_review(&mut self, key: &str, backend: &dyn UiBackend) {
        if key == "esc" {
            self.screen = Screen::Home;
            return;
        }
        if key == "a" || key == "enter" {
            if let Some(plan) = self.snapshot.organize.as_ref() {
                self.send(
                    backend,
                    UiCommand::ApprovePlan {
                        id: plan.id.clone(),
                    },
                );
            }
        } else if key == "c"
            && let Some(plan) = self.snapshot.organize.as_ref()
        {
            self.send(
                backend,
                UiCommand::CommitPlan {
                    id: plan.id.clone(),
                    digest: plan.digest.clone(),
                },
            );
        }
    }

    fn on_progress(&mut self, key: &str, backend: &dyn UiBackend) {
        if let Some(stuck) = self.snapshot.progress.stuck.clone() {
            if key == "1" {
                backend.decide_stuck_now(&stuck.device, UiStuckChoice::KeepWaiting);
            } else if key == "2" {
                backend.decide_stuck_now(&stuck.device, UiStuckChoice::SkipFile);
            } else if key == "3" {
                backend.decide_stuck_now(&stuck.device, UiStuckChoice::SkipDevice);
            }
        }
        if key == "p" {
            if self.snapshot.progress.paused {
                backend.resume_now();
            } else {
                backend.pause_now();
            }
        } else if key == "esc" {
            backend.cancel_now();
            self.screen = Screen::Home;
            self.send(backend, UiCommand::LoadHome);
        }
    }

    fn advance_wizard(&mut self, backend: &dyn UiBackend) {
        self.wizard_step = self.wizard_step.next();
        self.save_wizard(backend);
    }

    fn save_wizard(&mut self, backend: &dyn UiBackend) {
        let answers = format!(
            "{{\"folder\":\"{}\",\"exclude_network\":{},\"metadata_only\":{},\"archives\":\"{}\",\"include_system\":{},\"include_application\":{}}}",
            self.wizard
                .folder
                .replace('\\', "\\\\")
                .replace('"', "\\\""),
            self.wizard.exclude_network,
            self.wizard.metadata_only,
            self.wizard.archives,
            self.wizard.include_system,
            self.wizard.include_application
        );
        self.send(
            backend,
            UiCommand::SaveWizard {
                step: self.wizard_step.index(),
                answers_json: answers,
            },
        );
    }

    fn start_catalog(&mut self, backend: &dyn UiBackend, resume: bool) {
        let mut exclude = Vec::new();
        if self.wizard.exclude_network {
            exclude.push("network".to_string());
            exclude.push("cloud".to_string());
        }
        self.send(backend, UiCommand::ClearWizard);
        self.send(
            backend,
            UiCommand::StartCatalog(UiCatalogRequest {
                roots: vec![self.wizard.folder.clone()],
                exclude_classes: exclude,
                archives: self.wizard.archives.clone(),
                metadata_only: self.wizard.metadata_only,
                include_system: self.wizard.include_system,
                include_application: self.wizard.include_application,
                resume,
            }),
        );
        self.screen = Screen::Progress;
    }

    fn restore_wizard(&mut self) {
        let Some(home) = self.snapshot.home.as_ref() else {
            return;
        };
        if let Some(step) = home.wizard_step {
            self.wizard_step = match step {
                1 => WizardStep::Devices,
                2 => WizardStep::Analyze,
                3 => WizardStep::Archives,
                4 => WizardStep::Content,
                5 => WizardStep::Live,
                6 => WizardStep::Summary,
                _ => WizardStep::Folders,
            };
        }
        let Some(json) = home.wizard_answers.as_deref() else {
            return;
        };
        if let Some(folder) = json_string_field(json, "folder") {
            self.wizard.folder = folder;
        }
        if let Some(value) = json_bool_field(json, "exclude_network") {
            self.wizard.exclude_network = value;
        }
        if let Some(value) = json_bool_field(json, "metadata_only") {
            self.wizard.metadata_only = value;
        }
        if let Some(archives) = json_string_field(json, "archives") {
            self.wizard.archives = archives;
        }
        if let Some(value) = json_bool_field(json, "include_system") {
            self.wizard.include_system = value;
        }
        if let Some(value) = json_bool_field(json, "include_application") {
            self.wizard.include_application = value;
        }
    }

    fn show_selected_plan(&mut self, backend: &dyn UiBackend) {
        if let Some(plan) = self.snapshot.plans.get(self.plan_index) {
            self.send(
                backend,
                UiCommand::ShowPlan {
                    id: plan.id.clone(),
                },
            );
        }
    }

    fn send(&mut self, backend: &dyn UiBackend, command: UiCommand) {
        match backend.try_command(command) {
            Ok(()) => {}
            Err(UiBusy::Busy) => {
                self.status = self.locale.text("busy");
            }
            Err(UiBusy::Stopped) => {
                self.status = self.locale.text("error-generic");
            }
        }
    }
}

fn json_string_field(json: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\":\"");
    let start = json.find(&needle)? + needle.len();
    let rest = json.get(start..)?;
    let mut out = String::new();
    let mut chars = rest.chars();
    while let Some(ch) = chars.next() {
        if ch == '"' {
            return Some(out);
        }
        if ch == '\\' {
            match chars.next() {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => break,
            }
        } else {
            out.push(ch);
        }
    }
    None
}

fn next_clash(current: &str) -> String {
    match current {
        "number" => "date",
        "date" => "month",
        "month" => "date_time",
        "date_time" => "original_folder",
        "original_folder" => "content_code",
        "content_code" => "no_rename",
        _ => "number",
    }
    .to_string()
}

fn json_bool_field(json: &str, key: &str) -> Option<bool> {
    let needle = format!("\"{key}\":");
    let start = json.find(&needle)? + needle.len();
    let rest = json.get(start..)?;
    if rest.starts_with("true") {
        Some(true)
    } else if rest.starts_with("false") {
        Some(false)
    } else {
        None
    }
}
