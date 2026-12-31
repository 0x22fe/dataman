//! Process identity used to tell a crashed run from a live one.

use std::process;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

/// Process id and start time recorded on every `operation` row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProcessIdentity {
    /// Operating-system process id.
    pub pid: u32,
    /// Start time in milliseconds since the Unix epoch.
    pub start_ms: i64,
}

static CURRENT: OnceLock<ProcessIdentity> = OnceLock::new();

/// Identity of this process.
#[must_use]
pub fn current_process() -> ProcessIdentity {
    *CURRENT.get_or_init(|| ProcessIdentity {
        pid: process::id(),
        start_ms: process_start_ms(process::id()).unwrap_or_else(now_ms),
    })
}

/// True when `pid` still names a live process.
///
/// A reused pid whose start time cannot be confirmed is treated as live only
/// when the recorded start time matches, or when the OS cannot report a start
/// time and the pid exists.
#[must_use]
pub fn process_is_alive(pid: u32, start_ms: i64) -> bool {
    if pid == 0 {
        return false;
    }
    if pid == process::id() {
        return current_process().start_ms == start_ms || start_ms == 0;
    }
    match process_start_ms(pid) {
        Some(found) => found == start_ms,
        None => pid_exists(pid),
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| i64::try_from(duration.as_millis()).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

fn pid_exists(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    {
        std::path::Path::new(&format!("/proc/{pid}")).exists()
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false)
    }
    #[cfg(windows)]
    {
        let output = std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
            .output();
        match output {
            Ok(output) => {
                let text = String::from_utf8_lossy(&output.stdout);
                text.contains(&pid.to_string()) && !text.contains("No tasks")
            }
            Err(_) => false,
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = pid;
        false
    }
}

fn process_start_ms(pid: u32) -> Option<i64> {
    #[cfg(target_os = "linux")]
    {
        linux_start_ms(pid)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        None
    }
}

#[cfg(target_os = "linux")]
fn linux_start_ms(pid: u32) -> Option<i64> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let close = stat.rfind(')')?;
    let rest = stat.get(close + 2..)?;
    let start_ticks: u64 = rest.split_whitespace().nth(19)?.parse().ok()?;
    let ticks = clock_ticks_per_second()?;
    let boot_ms = linux_boot_ms()?;
    let start_ms = boot_ms.saturating_add((start_ticks.saturating_mul(1000)) / ticks);
    i64::try_from(start_ms).ok()
}

#[cfg(target_os = "linux")]
fn clock_ticks_per_second() -> Option<u64> {
    // Linux exposes CLK_TCK as 100 on every architecture dataman ships.
    Some(100)
}

#[cfg(target_os = "linux")]
fn linux_boot_ms() -> Option<u64> {
    let stat = std::fs::read_to_string("/proc/stat").ok()?;
    for line in stat.lines() {
        if let Some(value) = line.strip_prefix("btime ") {
            let seconds: u64 = value.trim().parse().ok()?;
            return Some(seconds.saturating_mul(1000));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{current_process, process_is_alive};

    #[test]
    fn current_process_is_alive() {
        let current = current_process();
        assert!(process_is_alive(current.pid, current.start_ms));
        assert!(!process_is_alive(0, 0));
    }
}
