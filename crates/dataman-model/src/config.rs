//! Typed `config.json` contents.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::SCHEMA_VERSION;
use crate::codes::{ClashStyle, DeviceClass};
use crate::path::StoredPath;

/// Root of `config.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// File format version.
    pub schema_version: u32,
    /// Catalog settings.
    pub catalog: CatalogConfig,
    /// Plan settings.
    pub plan: PlanConfig,
    /// Live catalog settings.
    pub live: LiveConfig,
    /// Deduplicate settings.
    pub dedupe: DedupeConfig,
    /// Patch settings.
    pub patch: PatchConfig,
    /// Organize settings.
    pub organize: OrganizeConfig,
    /// Removal settings.
    pub removal: RemovalConfig,
    /// History retention.
    pub history: HistoryConfig,
    /// Log retention.
    pub logs: LogsConfig,
    /// Secrets unlock settings.
    pub secrets: SecretsConfig,
    /// ffmpeg settings.
    pub ffmpeg: FfmpegConfig,
    /// Interface settings.
    pub ui: UiConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            catalog: CatalogConfig::default(),
            plan: PlanConfig::default(),
            live: LiveConfig::default(),
            dedupe: DedupeConfig::default(),
            patch: PatchConfig::default(),
            organize: OrganizeConfig::default(),
            removal: RemovalConfig::default(),
            history: HistoryConfig::default(),
            logs: LogsConfig::default(),
            secrets: SecretsConfig::default(),
            ffmpeg: FfmpegConfig::default(),
            ui: UiConfig::default(),
        }
    }
}

impl Config {
    /// Check ranges that the JSON types alone cannot enforce.
    ///
    /// # Errors
    ///
    /// Returns a path and message for the first invalid field.
    pub fn validate(&self) -> Result<(), (String, String)> {
        if self.schema_version != SCHEMA_VERSION {
            return Err((
                "schema_version".to_string(),
                format!("expected {SCHEMA_VERSION}, found {}", self.schema_version),
            ));
        }
        if self.catalog.memory_limit_bytes == 0 {
            return Err((
                "catalog.memory_limit_bytes".to_string(),
                "must be greater than 0".to_string(),
            ));
        }
        if self.catalog.stuck_read_seconds == 0 {
            return Err((
                "catalog.stuck_read_seconds".to_string(),
                "must be greater than 0".to_string(),
            ));
        }
        if self.catalog.archive_limits.max_depth == 0 {
            return Err((
                "catalog.archive_limits.max_depth".to_string(),
                "must be greater than 0".to_string(),
            ));
        }
        if self.catalog.archive_limits.max_ratio == 0 {
            return Err((
                "catalog.archive_limits.max_ratio".to_string(),
                "must be greater than 0".to_string(),
            ));
        }
        if !(0.0..=1.0).contains(&self.dedupe.text_overlap) {
            return Err((
                "dedupe.text_overlap".to_string(),
                "must be between 0 and 1".to_string(),
            ));
        }
        if !(0.0..=1.0).contains(&self.patch.min_saving_ratio) {
            return Err((
                "patch.min_saving_ratio".to_string(),
                "must be between 0 and 1".to_string(),
            ));
        }
        if self.history.read_only_max_rows == 0 {
            return Err((
                "history.read_only_max_rows".to_string(),
                "must be greater than 0".to_string(),
            ));
        }
        if self.logs.max_days == 0 {
            return Err((
                "logs.max_days".to_string(),
                "must be greater than 0".to_string(),
            ));
        }
        if self.logs.max_total_bytes == 0 {
            return Err((
                "logs.max_total_bytes".to_string(),
                "must be greater than 0".to_string(),
            ));
        }
        Ok(())
    }
}

/// Catalog settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CatalogConfig {
    /// Device classes left out of a catalog by default.
    pub exclude_device_classes: Vec<DeviceClass>,
    /// Globs left out of a catalog.
    pub exclude_globs: Vec<String>,
    /// How far to look inside archives.
    pub recurse_archives: RecurseArchives,
    /// Archive safety limits.
    pub archive_limits: ArchiveLimits,
    /// Shared memory limit for analysis.
    pub memory_limit_bytes: u64,
    /// Seconds before a stuck read is recorded as timed out.
    pub stuck_read_seconds: u64,
    /// Hours after which a catalog is stale.
    pub stale_after_hours: u64,
}

impl Default for CatalogConfig {
    fn default() -> Self {
        Self {
            exclude_device_classes: vec![DeviceClass::Network, DeviceClass::Cloud],
            exclude_globs: Vec::new(),
            recurse_archives: RecurseArchives::UserContent,
            archive_limits: ArchiveLimits::default(),
            memory_limit_bytes: 268_435_456,
            stuck_read_seconds: 300,
            stale_after_hours: 24,
        }
    }
}

/// How far cataloging looks inside archives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RecurseArchives {
    /// Do not look inside archives.
    Off,
    /// Look inside user archives only.
    UserContent,
    /// Look inside every archive.
    All,
}

/// Archive safety limits.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArchiveLimits {
    /// Maximum nesting depth.
    pub max_depth: u32,
    /// Maximum expanded size in bytes.
    pub max_expanded_bytes: u64,
    /// Maximum expansion ratio.
    pub max_ratio: u32,
    /// Maximum member count.
    pub max_members: u64,
}

impl Default for ArchiveLimits {
    fn default() -> Self {
        Self {
            max_depth: 4,
            max_expanded_bytes: 10_737_418_240,
            max_ratio: 200,
            max_members: 1_000_000,
        }
    }
}

/// Plan settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PlanConfig {
    /// Watch folders while a plan is open.
    pub watch_folders: bool,
}

impl Default for PlanConfig {
    fn default() -> Self {
        Self {
            watch_folders: true,
        }
    }
}

/// Live catalog settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LiveConfig {
    /// Live catalog scope.
    pub scope: LiveScope,
    /// Hours between full sweeps.
    pub full_sweep_hours: u64,
}

impl Default for LiveConfig {
    fn default() -> Self {
        Self {
            scope: LiveScope::WholeSystem,
            full_sweep_hours: 24,
        }
    }
}

/// Live catalog scope.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LiveScope {
    /// Whole system, as far as the account may read.
    WholeSystem,
}

/// Deduplicate settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DedupeConfig {
    /// Raw similarity distance limit.
    pub raw_distance: u32,
    /// Image distance limit.
    pub image_distance: u32,
    /// Text overlap threshold.
    pub text_overlap: f64,
}

impl Default for DedupeConfig {
    fn default() -> Self {
        Self {
            raw_distance: 30,
            image_distance: 31,
            text_overlap: 0.8,
        }
    }
}

/// Patch settings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PatchConfig {
    /// Minimum saving ratio.
    pub min_saving_ratio: f64,
    /// Minimum saving in bytes.
    pub min_saving_bytes: u64,
    /// Where patch files are written.
    pub location: PatchLocation,
}

impl Default for PatchConfig {
    fn default() -> Self {
        Self {
            min_saving_ratio: 0.5,
            min_saving_bytes: 4096,
            location: PatchLocation::Beside,
        }
    }
}

/// Where a patch file is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PatchLocation {
    /// Beside the kept file.
    Beside,
    /// In a `.dataman` folder in the same directory.
    DatamanFolder,
}

/// Organize settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OrganizeConfig {
    /// Default clash style.
    pub clash_style: ClashStyle,
    /// Project-folder overrides.
    pub units: OrganizeUnits,
}

impl Default for OrganizeConfig {
    fn default() -> Self {
        Self {
            clash_style: ClashStyle::Number,
            units: OrganizeUnits::default(),
        }
    }
}

/// Project-folder overrides.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OrganizeUnits {
    /// Folder names always treated as units.
    pub always: Vec<String>,
    /// Folder names never treated as units.
    pub never: Vec<String>,
}

/// Removal settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RemovalConfig {
    /// Default removal method.
    pub default: RemovalDefault,
}

impl Default for RemovalConfig {
    fn default() -> Self {
        Self {
            default: RemovalDefault::Trash,
        }
    }
}

/// Default removal method.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RemovalDefault {
    /// Move to trash.
    Trash,
    /// Delete permanently, still requiring approval.
    Delete,
}

/// History retention.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HistoryConfig {
    /// Days to keep per-file details.
    pub detail_days: u64,
    /// Maximum bytes of per-file details.
    pub detail_max_bytes: u64,
    /// Days to keep read-only operations.
    pub read_only_days: u64,
    /// Maximum number of read-only operations to keep.
    #[serde(default = "default_read_only_max_rows")]
    pub read_only_max_rows: u64,
}

fn default_read_only_max_rows() -> u64 {
    10_000
}

impl Default for HistoryConfig {
    fn default() -> Self {
        Self {
            detail_days: 365,
            detail_max_bytes: 2_147_483_648,
            read_only_days: 90,
            read_only_max_rows: 10_000,
        }
    }
}

/// Log settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LogsConfig {
    /// Log level.
    pub level: LogLevel,
    /// Days to keep logs.
    pub max_days: u64,
    /// Maximum total log bytes.
    pub max_total_bytes: u64,
}

impl Default for LogsConfig {
    fn default() -> Self {
        Self {
            level: LogLevel::Info,
            max_days: 30,
            max_total_bytes: 209_715_200,
        }
    }
}

/// Log level.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LogLevel {
    /// Error only.
    Error,
    /// Warnings and errors.
    Warn,
    /// Informational logs.
    Info,
    /// Debug logs.
    Debug,
    /// Trace logs.
    Trace,
}

/// Secrets settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SecretsConfig {
    /// Minutes before the master key locks.
    pub auto_lock_minutes: u64,
}

impl Default for SecretsConfig {
    fn default() -> Self {
        Self {
            auto_lock_minutes: 15,
        }
    }
}

/// ffmpeg settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FfmpegConfig {
    /// User-chosen ffmpeg path, if any.
    pub path: Option<StoredPath>,
    /// Suggest installing ffmpeg when it is missing.
    pub suggest: bool,
}

impl Default for FfmpegConfig {
    fn default() -> Self {
        Self {
            path: None,
            suggest: true,
        }
    }
}

/// Interface settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UiConfig {
    /// Interface language.
    pub language: UiLanguage,
    /// Colour theme.
    pub theme: UiTheme,
    /// Enable mouse input.
    pub mouse: bool,
    /// Reduce motion.
    pub reduced_motion: bool,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            language: UiLanguage::Auto,
            theme: UiTheme::Auto,
            mouse: true,
            reduced_motion: false,
        }
    }
}

/// Interface language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UiLanguage {
    /// Use the system language.
    Auto,
    /// English.
    En,
    /// French.
    Fr,
    /// Spanish.
    Es,
}

/// Interface theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UiTheme {
    /// Choose from the terminal.
    Auto,
    /// Light theme.
    Light,
    /// Dark theme.
    Dark,
    /// 16-colour theme.
    Sixteen,
}

#[cfg(test)]
mod tests {
    use super::Config;
    use serde_json::json;

    #[test]
    fn default_config_matches_the_plan() {
        let value = serde_json::to_value(Config::default()).unwrap();
        assert_eq!(
            value,
            json!({
              "schema_version": 1,
              "catalog": {
                "exclude_device_classes": ["network", "cloud"],
                "exclude_globs": [],
                "recurse_archives": "user_content",
                "archive_limits": { "max_depth": 4, "max_expanded_bytes": 10737418240u64, "max_ratio": 200, "max_members": 1000000 },
                "memory_limit_bytes": 268435456,
                "stuck_read_seconds": 300,
                "stale_after_hours": 24
              },
              "plan": { "watch_folders": true },
              "live": { "scope": "whole_system", "full_sweep_hours": 24 },
              "dedupe": { "raw_distance": 30, "image_distance": 31, "text_overlap": 0.8 },
              "patch": { "min_saving_ratio": 0.5, "min_saving_bytes": 4096, "location": "beside" },
              "organize": {
                "clash_style": "number",
                "units": { "always": [], "never": [] }
              },
              "removal": { "default": "trash" },
              "history": { "detail_days": 365, "detail_max_bytes": 2147483648u64, "read_only_days": 90, "read_only_max_rows": 10000 },
              "logs": { "level": "info", "max_days": 30, "max_total_bytes": 209715200 },
              "secrets": { "auto_lock_minutes": 15 },
              "ffmpeg": { "path": null, "suggest": true },
              "ui": { "language": "auto", "theme": "auto", "mouse": true, "reduced_motion": false }
            })
        );
        Config::default().validate().unwrap();
    }
}
