//! How many readers a device may run at once.

use dataman_model::DeviceClass;
use dataman_platform::DeviceInfo;

/// Reader count policy for one device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReaderPlan {
    /// One reader, jobs taken in folder order.
    Spinning {
        /// Always 1.
        readers: usize,
    },
    /// One reader per CPU core, up to 8.
    SolidState {
        /// Reader count.
        readers: usize,
    },
    /// Two readers.
    Network {
        /// Always 2.
        readers: usize,
    },
    /// Starts at 2 and adds more only while speed improves.
    Unknown {
        /// Starting reader count.
        start: usize,
        /// Upper bound.
        max: usize,
    },
}

impl ReaderPlan {
    /// Readers to start with.
    #[must_use]
    pub fn start_readers(self) -> usize {
        match self {
            Self::Spinning { readers }
            | Self::SolidState { readers }
            | Self::Network { readers } => readers,
            Self::Unknown { start, .. } => start,
        }
    }

    /// True when jobs should be taken in folder order.
    #[must_use]
    pub fn folder_order(self) -> bool {
        matches!(self, Self::Spinning { .. })
    }
}

/// Choose a reader plan from the device class and capability bits.
#[must_use]
pub fn reader_plan(device: &DeviceInfo) -> ReaderPlan {
    if device.class == DeviceClass::Network || device.is_network() {
        return ReaderPlan::Network { readers: 2 };
    }
    if device.is_spinning_disk() {
        return ReaderPlan::Spinning { readers: 1 };
    }
    if device.is_solid_state() {
        let cores = std::thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .unwrap_or(1);
        return ReaderPlan::SolidState {
            readers: cores.clamp(1, 8),
        };
    }
    ReaderPlan::Unknown { start: 2, max: 8 }
}
