//! Device listing and classification.

use std::path::PathBuf;

use dataman_model::{DeviceCapability, DeviceClass};

/// One mounted volume.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
    /// Filesystem UUID, volume GUID, or a derived fallback.
    pub stable_key: String,
    /// Volume label, if any.
    pub label: Option<String>,
    /// Device class.
    pub class: DeviceClass,
    /// Filesystem type name, such as `ext4` or `NTFS`.
    pub fs_type: String,
    /// Mount path.
    pub mount_path: PathBuf,
    /// Capability bits from [`DeviceCapability`].
    pub capabilities: i64,
    /// Total bytes, if known.
    pub total_bytes: Option<u64>,
    /// Free bytes, if known.
    pub free_bytes: Option<u64>,
}

impl DeviceInfo {
    /// True when this volume is a network mount.
    #[must_use]
    pub fn is_network(&self) -> bool {
        self.class == DeviceClass::Network
    }

    /// True when hard links are supported.
    #[must_use]
    pub fn has_hard_links(&self) -> bool {
        self.capabilities & DeviceCapability::HARD_LINKS != 0
    }

    /// True when the volume is known to be a spinning disk.
    #[must_use]
    pub fn is_spinning_disk(&self) -> bool {
        self.capabilities & DeviceCapability::SPINNING_DISK != 0
    }

    /// True when the volume is known to be solid-state.
    ///
    /// A volume that is neither spinning nor marked solid-state is treated as
    /// unknown by the worker layer.
    #[must_use]
    pub fn is_solid_state(&self) -> bool {
        self.capabilities & DeviceCapability::SOLID_STATE != 0
    }
}

/// Filesystem types treated as network mounts.
#[must_use]
pub fn is_network_fs(fs_type: &str) -> bool {
    let lower = fs_type.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "nfs"
            | "nfs4"
            | "cifs"
            | "smb"
            | "smb2"
            | "smb3"
            | "smbfs"
            | "ncpfs"
            | "afs"
            | "coda"
            | "9p"
            | "fuse.sshfs"
            | "fuse.rclone"
            | "sshfs"
            | "afpfs"
            | "webdav"
            | "osxfuse"
    ) || lower.contains("nfs")
        || lower.contains("smb")
        || lower.contains("cifs")
}

/// Filesystem types that cannot create hard links.
#[must_use]
pub fn fs_lacks_hard_links(fs_type: &str) -> bool {
    matches!(
        fs_type.to_ascii_lowercase().as_str(),
        "vfat" | "fat" | "fat32" | "exfat" | "msdos" | "umsdos"
    )
}

/// Filesystem types that usually ignore case.
#[must_use]
pub fn fs_ignores_case(fs_type: &str) -> bool {
    matches!(
        fs_type.to_ascii_lowercase().as_str(),
        "vfat" | "fat" | "fat32" | "exfat" | "msdos" | "ntfs" | "apfs" | "hfs" | "hfsplus"
    )
}
