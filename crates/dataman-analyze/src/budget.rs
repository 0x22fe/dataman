//! Shared memory limit for analysis, including kept file bytes.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Default shared memory limit: 256 MB.
pub const DEFAULT_MEMORY_LIMIT: u64 = 268_435_456;

/// Bytes currently reserved from the shared analysis budget.
#[derive(Debug, Clone)]
pub struct MemoryBudget {
    limit: u64,
    used: Arc<AtomicU64>,
}

impl MemoryBudget {
    /// Create a budget of `limit` bytes.
    #[must_use]
    pub fn new(limit: u64) -> Self {
        Self {
            limit: limit.max(1),
            used: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Bytes currently reserved.
    #[must_use]
    pub fn used(&self) -> u64 {
        self.used.load(Ordering::SeqCst)
    }

    /// Configured limit.
    #[must_use]
    pub fn limit(&self) -> u64 {
        self.limit
    }

    /// Try to reserve `bytes`. Returns a guard that releases them on drop.
    #[must_use]
    pub fn try_acquire(&self, bytes: u64) -> Option<MemoryGuard> {
        loop {
            let used = self.used.load(Ordering::SeqCst);
            let next = used.saturating_add(bytes);
            if next > self.limit {
                return None;
            }
            if self
                .used
                .compare_exchange(used, next, Ordering::SeqCst, Ordering::SeqCst)
                .is_ok()
            {
                return Some(MemoryGuard {
                    budget: self.clone(),
                    bytes,
                });
            }
        }
    }

    fn release(&self, bytes: u64) {
        self.used.fetch_sub(bytes, Ordering::SeqCst);
    }
}

impl Default for MemoryBudget {
    fn default() -> Self {
        Self::new(DEFAULT_MEMORY_LIMIT)
    }
}

/// Reservation from a [`MemoryBudget`]. Dropping it returns the bytes.
#[derive(Debug)]
pub struct MemoryGuard {
    budget: MemoryBudget,
    bytes: u64,
}

impl Drop for MemoryGuard {
    fn drop(&mut self) {
        self.budget.release(self.bytes);
    }
}
