//! Integer codes stored in the catalog and journal, mapped to Rust enums.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

macro_rules! code_enum {
    (
        $(#[$enum_meta:meta])*
        $name:ident {
            $(
                $(#[$variant_meta:meta])*
                $variant:ident = $code:expr
            ),+ $(,)?
        }
    ) => {
        $(#[$enum_meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
        #[serde(rename_all = "snake_case")]
        #[repr(i64)]
        pub enum $name {
            $(
                $(#[$variant_meta])*
                $variant = $code,
            )+
        }

        impl $name {
            /// Integer code stored in SQLite.
            #[must_use]
            pub const fn code(self) -> i64 {
                self as i64
            }

            /// Parse a stored integer code.
            #[must_use]
            pub const fn from_code(code: i64) -> Option<Self> {
                match code {
                    $($code => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }
    };
}

code_enum! {
    /// Device class stored in `device.class`.
    DeviceClass {
        /// Internal disk.
        Internal = 0,
        /// External disk.
        External = 1,
        /// Removable media.
        Removable = 2,
        /// Network mount.
        Network = 3,
        /// Cloud placeholder volume.
        Cloud = 4,
        /// Virtual filesystem.
        Virtual = 5,
        /// Optical disc.
        Optical = 6,
    }
}

/// Capability bits stored in `device.capabilities`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DeviceCapability;

impl DeviceCapability {
    /// Volume supports hard links.
    pub const HARD_LINKS: i64 = 1 << 0;
    /// Volume supports clones.
    pub const CLONES: i64 = 1 << 1;
    /// Volume ignores case.
    pub const IGNORES_CASE: i64 = 1 << 2;
    /// Volume normalizes names.
    pub const NORMALIZES_NAMES: i64 = 1 << 3;
    /// Volume is read-only.
    pub const READ_ONLY: i64 = 1 << 4;
    /// Volume is a spinning disk.
    pub const SPINNING_DISK: i64 = 1 << 5;
    /// Volume is solid-state. Used by the worker layer to pick reader counts.
    pub const SOLID_STATE: i64 = 1 << 6;
}

code_enum! {
    /// Scan state stored in `scan.state`.
    ScanState {
        /// Listing names and metadata.
        Listing = 0,
        /// Reading file contents.
        Analyzing = 1,
        /// Scan finished.
        Complete = 2,
        /// Scan was interrupted.
        Interrupted = 3,
        /// Scan failed.
        Failed = 4,
    }
}

code_enum! {
    /// Entry kind stored in `entry.kind`.
    EntryKind {
        /// Regular file.
        File = 0,
        /// Symbolic link.
        Symlink = 1,
        /// Any other directory entry.
        Other = 2,
    }
}

code_enum! {
    /// File class stored in `entry.class`.
    FileClass {
        /// Class is not known yet.
        Unknown = 0,
        /// User asset such as a photo or document.
        Asset = 1,
        /// Executable program.
        Executable = 2,
        /// Configuration file.
        Config = 3,
    }
}

code_enum! {
    /// Origin stored in `entry.origin` and `directory.origin`.
    Origin {
        /// Origin is not known yet.
        Unknown = 0,
        /// Created by the user.
        User = 1,
        /// Created by an application.
        Application = 2,
        /// Part of the operating system.
        System = 3,
    }
}

code_enum! {
    /// Sensitivity stored in `entry.sensitivity`.
    Sensitivity {
        /// Not sensitive.
        None = 0,
        /// Private key material.
        PrivateKey = 1,
        /// Credentials.
        Credentials = 2,
        /// Locked archive.
        LockedArchive = 3,
        /// Marked sensitive by the user.
        MarkedByUser = 4,
    }
}

code_enum! {
    /// Analysis state stored in `entry.analysis_state`.
    AnalysisState {
        /// Waiting to be analyzed.
        Pending = 0,
        /// Analysis finished.
        Done = 1,
        /// Analysis skipped.
        Skipped = 2,
        /// Analysis failed.
        Failed = 3,
    }
}

code_enum! {
    /// Presence stored in `entry.presence`.
    Presence {
        /// Name is present on disk.
        Present = 0,
        /// Name is missing.
        Missing = 1,
    }
}

code_enum! {
    /// Raw similarity hash status stored in `content.raw_hash_status`.
    RawHashStatus {
        /// Hash covers the whole file.
        Ok = 0,
        /// Hash covers only the first 16 MB.
        First16MbOnly = 1,
        /// File is too small to hash.
        TooSmall = 2,
        /// File is too uniform to hash.
        TooUniform = 3,
        /// Hash was skipped.
        Skipped = 4,
    }
}

code_enum! {
    /// Type-specific hash status stored in `content.type_hash_status`.
    TypeHashStatus {
        /// No type hash is needed.
        NotNeeded = 0,
        /// Type hash is pending.
        Pending = 1,
        /// Type hash is done.
        Done = 2,
        /// ffmpeg is missing.
        FfmpegMissing = 3,
        /// File is too large.
        TooLarge = 4,
        /// Type is unsupported.
        Unsupported = 5,
        /// Type hash failed.
        Failed = 6,
    }
}

code_enum! {
    /// Similarity algorithm stored in `similarity.algorithm`.
    SimilarityAlgorithm {
        /// PDQ image hash.
        Pdq = 0,
        /// Chromaprint audio hash.
        Chromaprint = 1,
        /// MinHash for text.
        MinHash = 2,
        /// Video frame hashes.
        VideoFrames = 3,
    }
}

code_enum! {
    /// Archive format stored in `archive.format`.
    ArchiveFormat {
        /// Zip.
        Zip = 0,
        /// Tar.
        Tar = 1,
        /// 7z.
        SevenZ = 2,
        /// RAR.
        Rar = 3,
        /// ISO.
        Iso = 4,
        /// DMG.
        Dmg = 5,
    }
}

code_enum! {
    /// Archive encryption stored in `archive.encryption`.
    ArchiveEncryption {
        /// Not encrypted.
        None = 0,
        /// Contents are encrypted.
        Contents = 1,
        /// Names and contents are encrypted.
        NamesAndContents = 2,
    }
}

code_enum! {
    /// Archive listing status stored in `archive.status`.
    ArchiveStatus {
        /// Listing finished.
        Complete = 0,
        /// Listing skipped.
        Skipped = 1,
        /// Archive is locked.
        Locked = 2,
        /// A safety limit was reached.
        LimitReached = 3,
        /// Archive is damaged.
        Damaged = 4,
        /// Format is unsupported.
        Unsupported = 5,
    }
}

code_enum! {
    /// Issue code stored in `issue.code`.
    IssueCode {
        /// Permission denied.
        NotPermitted = 0,
        /// File vanished during the scan.
        Vanished = 1,
        /// File changed while it was being read.
        ChangedWhileReading = 2,
        /// Read timed out.
        TimedOut = 3,
    }
}

code_enum! {
    /// Watch backend stored in `watch_state.backend`.
    WatchBackend {
        /// No live backend.
        None = 0,
        /// Linux fanotify.
        Fanotify = 1,
        /// Linux inotify.
        Inotify = 2,
        /// macOS FSEvents.
        FsEvents = 3,
        /// Windows ReadDirectoryChangesW.
        ReadDirectoryChanges = 4,
        /// Windows USN journal.
        Usn = 5,
    }
}

code_enum! {
    /// Watch coverage stored in `watch_state.coverage`.
    WatchCoverage {
        /// Live events.
        Live = 0,
        /// Periodic rescan only.
        PeriodicRescanOnly = 1,
        /// Not permitted.
        NotPermitted = 2,
    }
}

code_enum! {
    /// Plan kind stored in `plan.kind`.
    PlanKind {
        /// Deduplicate plan.
        Deduplicate = 0,
        /// Organize plan.
        Organize = 1,
        /// Consolidate plan.
        Consolidate = 2,
        /// Patch restore plan.
        PatchRestore = 3,
        /// Undo plan.
        Undo = 4,
    }
}

code_enum! {
    /// Plan state stored in `plan.state`.
    PlanState {
        /// Draft plan.
        Draft = 0,
        /// Ready to approve.
        Ready = 1,
        /// Commit in progress.
        Committing = 2,
        /// Commit paused.
        Paused = 3,
        /// Needs attention after a crash or clash.
        NeedsAttention = 4,
        /// Commit finished.
        Committed = 5,
        /// Plan abandoned.
        Abandoned = 6,
    }
}

code_enum! {
    /// Command stored in `operation.command`.
    OperationCommand {
        /// Catalog command.
        Catalog = 0,
        /// Stats command.
        Stats = 1,
        /// Find command.
        Find = 2,
        /// Organize command.
        Organize = 3,
        /// Commit command.
        Commit = 4,
        /// Undo command.
        Undo = 5,
        /// Config change.
        ConfigChange = 6,
        /// ffmpeg install.
        FfmpegInstall = 7,
        /// Deduplicate command.
        Deduplicate = 8,
        /// Consolidate command.
        Consolidate = 9,
        /// Devices command.
        Devices = 10,
        /// History command.
        History = 11,
        /// Patch command.
        Patch = 12,
        /// Scheme command.
        Scheme = 13,
        /// Secrets command.
        Secrets = 14,
        /// MCP tool call.
        Mcp = 15,
        /// Doctor command.
        Doctor = 16,
        /// Logs command.
        Logs = 17,
        /// Plan command other than commit.
        Plan = 18,
    }
}

code_enum! {
    /// Source stored in `operation.source`.
    OperationSource {
        /// TUI.
        Tui = 0,
        /// CLI.
        Cli = 1,
        /// MCP server.
        Mcp = 2,
    }
}

code_enum! {
    /// MCP access level stored in `operation.mcp_access`.
    McpAccess {
        /// Totals only.
        Stats = 0,
        /// Read catalog and history.
        Read = 1,
        /// Build plans.
        Plan = 2,
        /// Commit after confirmation.
        Commit = 3,
        /// Commit without asking.
        Full = 4,
    }
}

code_enum! {
    /// Operation status stored in `operation.status`.
    OperationStatus {
        /// Still running.
        Running = 0,
        /// Finished.
        Finished = 1,
        /// Finished with skips.
        FinishedWithSkips = 2,
        /// Cancelled.
        Cancelled = 3,
        /// Interrupted.
        Interrupted = 4,
        /// Failed.
        Failed = 5,
    }
}

code_enum! {
    /// Who suggested a plan group, stored in `plan_group.suggested_by`.
    SuggestionSource {
        /// User rule.
        Rule = 0,
        /// Built-in heuristic.
        Heuristic = 1,
        /// LLM.
        Llm = 2,
        /// Decision model.
        DecisionModel = 3,
        /// User choice.
        User = 4,
    }
}

code_enum! {
    /// File-change kind stored in `file_change.kind`.
    ChangeKind {
        /// Create a folder.
        CreateFolder = 0,
        /// Add a hard link.
        AddHardLink = 1,
        /// Rename a file or unit.
        Rename = 2,
        /// Remove an old name after the new name is confirmed.
        RemoveOldName = 3,
        /// Copy to another volume.
        CopyToVolume = 4,
        /// Move to trash.
        MoveToTrash = 5,
        /// Delete permanently.
        DeletePermanently = 6,
        /// Write a patch.
        WritePatch = 7,
        /// Remove an empty folder.
        RemoveEmptyFolder = 8,
        /// Restore a file from the trash to its original path.
        RestoreFromTrash = 9,
        /// Copy a surviving identical file back, without removing the source.
        RestoreCopy = 10,
        /// Rebuild an original file from a patch and its keeper.
        RestorePatch = 11,
    }
}

code_enum! {
    /// Approval stored in `file_change.approval`.
    Approval {
        /// Waiting for approval.
        Waiting = 0,
        /// Approved.
        Approved = 1,
        /// Rejected.
        Rejected = 2,
        /// Out of date because the file changed.
        OutOfDate = 3,
    }
}

code_enum! {
    /// Channel stored in `approval.channel`.
    ApprovalChannel {
        /// Approved in the TUI.
        Tui = 0,
        /// Approved in the CLI.
        Cli = 1,
        /// Approved through an MCP confirmation prompt.
        McpConfirmation = 2,
        /// Approved by MCP full access.
        McpFullAccess = 3,
    }
}

code_enum! {
    /// Change state stored in `file_change.state`.
    ChangeState {
        /// Planned, not started.
        Planned = 0,
        /// Started.
        Started = 1,
        /// Done.
        Done = 2,
        /// Skipped.
        Skipped = 3,
        /// Failed.
        Failed = 4,
        /// Needs attention.
        NeedsAttention = 5,
    }
}

code_enum! {
    /// Clash style stored in `file_change.clash_style`.
    ClashStyle {
        /// Ascending number, the default.
        Number = 0,
        /// Date.
        Date = 1,
        /// Month.
        Month = 2,
        /// Date and time.
        DateTime = 3,
        /// Original folder name.
        OriginalFolder = 4,
        /// Short content code.
        ContentCode = 5,
        /// Keep the name and use a subfolder.
        NoRename = 6,
    }
}

impl ClashStyle {
    /// English name used by `--clash`, JSON and `--help`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Number => "number",
            Self::Date => "date",
            Self::Month => "month",
            Self::DateTime => "date_time",
            Self::OriginalFolder => "original_folder",
            Self::ContentCode => "content_code",
            Self::NoRename => "no_rename",
        }
    }

    /// Parse a `--clash` name.
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "number" => Some(Self::Number),
            "date" => Some(Self::Date),
            "month" => Some(Self::Month),
            "date_time" | "datetime" | "date-time" => Some(Self::DateTime),
            "original_folder" | "original-folder" | "folder" => Some(Self::OriginalFolder),
            "content_code" | "content-code" | "hash" => Some(Self::ContentCode),
            "no_rename" | "no-rename" | "none" => Some(Self::NoRename),
            _ => None,
        }
    }
}

code_enum! {
    /// Undo state stored in `file_change.undo_state`.
    UndoState {
        /// Change was not carried out.
        NotCarriedOut = 0,
        /// Change can be undone.
        CanUndo = 1,
        /// Change was undone.
        Undone = 2,
        /// Undo has a conflict.
        Conflict = 3,
        /// Change cannot be undone.
        CannotUndo = 4,
    }
}

code_enum! {
    /// Undo reason stored in `file_change.undo_reason`.
    UndoReason {
        /// Trash was emptied.
        TrashEmptied = 0,
        /// No identical copy is left.
        NoCopyLeft = 1,
        /// File was edited since the change.
        EditedSince = 2,
        /// Drive is not connected.
        DriveNotConnected = 3,
        /// Keeper was edited, so a patch cannot restore.
        KeeperEdited = 4,
    }
}

#[cfg(test)]
mod tests {
    use super::{ClashStyle, DeviceClass, OperationStatus};

    #[test]
    fn device_class_codes_match_the_schema() {
        assert_eq!(DeviceClass::Internal.code(), 0);
        assert_eq!(DeviceClass::Optical.code(), 6);
        assert_eq!(DeviceClass::from_code(3), Some(DeviceClass::Network));
        assert_eq!(DeviceClass::from_code(7), None);
    }

    #[test]
    fn running_status_is_zero() {
        assert_eq!(OperationStatus::Running.code(), 0);
    }

    #[test]
    fn default_clash_style_is_number() {
        assert_eq!(ClashStyle::Number.code(), 0);
    }
}
