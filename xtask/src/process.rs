//! Process helpers with a deadline and process-tree cleanup.

use std::collections::HashSet;
use std::io::{self, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

/// Failure while running an external command.
#[derive(Debug)]
pub enum ProcessError {
    /// The command could not be started or waited on.
    Io(io::Error),
    /// The command exited with a non-zero status.
    Failed {
        /// Program name and arguments, for the error message.
        command: String,
        /// Exit status if the process was reaped.
        status: Option<i32>,
        /// Combined stdout and stderr when captured.
        output: String,
    },
    /// The command ran past the deadline and was killed.
    Timeout {
        /// Program name and arguments, for the error message.
        command: String,
    },
}

impl std::fmt::Display for ProcessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(error) => write!(f, "{error}"),
            Self::Failed {
                command,
                status,
                output,
            } => {
                write!(f, "`{command}` failed")?;
                if let Some(code) = status {
                    write!(f, " with status {code}")?;
                }
                if !output.is_empty() {
                    write!(f, "\n{output}")?;
                }
                Ok(())
            }
            Self::Timeout { command } => write!(f, "`{command}` exceeded the time limit"),
        }
    }
}

impl From<io::Error> for ProcessError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

/// Run `program` with `args` in `dir`, inheriting stdio, until `deadline`.
pub fn run_inherited(
    dir: &Path,
    program: &str,
    args: &[&str],
    deadline: Instant,
    extra_env: &[(&str, &str)],
) -> Result<(), ProcessError> {
    run(dir, program, args, deadline, extra_env, false).map(|_| ())
}

/// Run `program` with `args` in `dir`, capturing output, until `deadline`.
///
/// Stdout and stderr are read while the child runs, so a full pipe cannot stall
/// the child. The deadline still applies after the child exits, while leftover
/// descendants are stopped and the captured pipes are drained.
pub fn run_captured(
    dir: &Path,
    program: &str,
    args: &[&str],
    deadline: Instant,
    extra_env: &[(&str, &str)],
) -> Result<String, ProcessError> {
    run(dir, program, args, deadline, extra_env, true)
}

fn run(
    dir: &Path,
    program: &str,
    args: &[&str],
    deadline: Instant,
    extra_env: &[(&str, &str)],
    capture: bool,
) -> Result<String, ProcessError> {
    let command_text = format_command(program, args);
    if Instant::now() >= deadline {
        return Err(ProcessError::Timeout {
            command: command_text,
        });
    }

    let mut command = Command::new(program);
    command.args(args).current_dir(dir);
    for (key, value) in extra_env {
        command.env(key, value);
    }
    configure_process_group(&mut command);
    if capture {
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
    }

    let mut child = command.spawn()?;
    let root = child.id();
    let mut known_pids = HashSet::new();
    let mut known_pgids = HashSet::new();
    known_pids.insert(root);
    known_pgids.insert(root);
    let stdout_rx = spawn_drain(child.stdout.take());
    let stderr_rx = spawn_drain(child.stderr.take());

    loop {
        remember_descendants(root, &mut known_pids, &mut known_pgids);
        if Instant::now() >= deadline {
            stop_known(&known_pids, &known_pgids, &mut child);
            return Err(ProcessError::Timeout {
                command: command_text,
            });
        }
        match child.try_wait()? {
            Some(status) => {
                // cargo-nextest and each test run in their own process groups
                // and inherit the captured pipes. Killing only the parent
                // leaves those writers alive, and the drain never sees EOF.
                remember_descendants(root, &mut known_pids, &mut known_pgids);
                stop_known(&known_pids, &known_pgids, &mut child);
                let stdout_buf = recv_drain(stdout_rx, deadline, &command_text)?;
                let stderr_buf = recv_drain(stderr_rx, deadline, &command_text)?;
                let output = join_output(&stdout_buf, &stderr_buf);
                if status.success() {
                    return Ok(output);
                }
                return Err(ProcessError::Failed {
                    command: command_text,
                    status: status.code(),
                    output,
                });
            }
            None => thread::sleep(Duration::from_millis(50)),
        }
    }
}

fn spawn_drain<R>(pipe: Option<R>) -> Option<Receiver<io::Result<Vec<u8>>>>
where
    R: Read + Send + 'static,
{
    let mut pipe = pipe?;
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut buf = Vec::new();
        let result = pipe.read_to_end(&mut buf).map(|_| buf);
        let _ = tx.send(result);
    });
    Some(rx)
}

fn recv_drain(
    rx: Option<Receiver<io::Result<Vec<u8>>>>,
    deadline: Instant,
    command: &str,
) -> Result<Vec<u8>, ProcessError> {
    let Some(rx) = rx else {
        return Ok(Vec::new());
    };
    let remain = deadline.saturating_duration_since(Instant::now());
    match rx.recv_timeout(remain) {
        Ok(Ok(buf)) => Ok(buf),
        Ok(Err(error)) => Err(ProcessError::Io(error)),
        Err(_) => Err(ProcessError::Timeout {
            command: command.to_string(),
        }),
    }
}

fn join_output(stdout: &[u8], stderr: &[u8]) -> String {
    let mut output = String::new();
    output.push_str(&String::from_utf8_lossy(stdout));
    if !stderr.is_empty() {
        if !output.is_empty() && !output.ends_with('\n') {
            output.push('\n');
        }
        output.push_str(&String::from_utf8_lossy(stderr));
    }
    output
}

fn format_command(program: &str, args: &[&str]) -> String {
    let mut text = program.to_string();
    for arg in args {
        text.push(' ');
        text.push_str(arg);
    }
    text
}

fn configure_process_group(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(CREATE_NEW_PROCESS_GROUP);
    }
}

fn remember_descendants(root: u32, known_pids: &mut HashSet<u32>, known_pgids: &mut HashSet<u32>) {
    known_pids.insert(root);
    known_pgids.insert(root);
    let snapshot = process_snapshot();
    let mut changed = true;
    while changed {
        changed = false;
        for &(pid, ppid, pgid) in &snapshot {
            if pid <= 1 {
                continue;
            }
            let related = known_pids.contains(&pid)
                || known_pids.contains(&ppid)
                || known_pgids.contains(&pgid);
            if related && known_pids.insert(pid) {
                changed = true;
            }
            if related && pgid > 1 && known_pgids.insert(pgid) {
                changed = true;
            }
        }
    }
}

fn stop_known(known_pids: &HashSet<u32>, known_pgids: &HashSet<u32>, child: &mut Child) {
    let self_pid = std::process::id();
    for pid in known_pids {
        if *pid != self_pid {
            signal_pid(*pid, false);
        }
    }
    for pgid in known_pgids {
        if *pgid != self_pid {
            signal_group(*pgid, false);
        }
    }
    thread::sleep(Duration::from_millis(200));
    for pid in known_pids {
        if *pid != self_pid {
            signal_pid(*pid, true);
        }
    }
    for pgid in known_pgids {
        if *pgid != self_pid {
            signal_group(*pgid, true);
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

fn signal_pid(pid: u32, kill: bool) {
    if pid <= 1 {
        return;
    }
    #[cfg(unix)]
    {
        let sig = if kill { "-KILL" } else { "-TERM" };
        let _ = Command::new("kill")
            .args([sig, "--", &pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(windows)]
    {
        let _ = kill;
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

fn signal_group(pgid: u32, kill: bool) {
    if pgid <= 1 {
        return;
    }
    #[cfg(unix)]
    {
        let sig = if kill { "-KILL" } else { "-TERM" };
        // `--` is required: without it, `kill -TERM -PID` does not signal the group.
        let _ = Command::new("kill")
            .args([sig, "--", &format!("-{pgid}")])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(windows)]
    {
        let _ = (pgid, kill);
    }
}

fn process_snapshot() -> Vec<(u32, u32, u32)> {
    #[cfg(target_os = "linux")]
    {
        linux_process_snapshot()
    }
    #[cfg(all(unix, not(target_os = "linux")))]
    {
        ps_process_snapshot()
    }
    #[cfg(windows)]
    {
        windows_process_snapshot()
    }
}

#[cfg(target_os = "linux")]
fn linux_process_snapshot() -> Vec<(u32, u32, u32)> {
    let mut rows = Vec::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return rows;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|text| text.parse::<u32>().ok()) else {
            continue;
        };
        if let Some((ppid, pgid)) = linux_ppid_pgid(pid) {
            rows.push((pid, ppid, pgid));
        }
    }
    rows
}

#[cfg(target_os = "linux")]
fn linux_ppid_pgid(pid: u32) -> Option<(u32, u32)> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let after_comm = stat.rsplit_once(')')?.1;
    let mut parts = after_comm.split_whitespace();
    let _state = parts.next()?;
    let ppid = parts.next()?.parse().ok()?;
    let pgid = parts.next()?.parse().ok()?;
    Some((ppid, pgid))
}

#[cfg(all(unix, not(target_os = "linux")))]
fn ps_process_snapshot() -> Vec<(u32, u32, u32)> {
    let output = Command::new("ps")
        .args(["-axo", "pid=,ppid=,pgid="])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let pid = parts.next()?.parse().ok()?;
            let ppid = parts.next()?.parse().ok()?;
            let pgid = parts.next()?.parse().ok()?;
            Some((pid, ppid, pgid))
        })
        .collect()
}

#[cfg(windows)]
fn windows_process_snapshot() -> Vec<(u32, u32, u32)> {
    let output = Command::new("wmic")
        .args(["process", "get", "ProcessId,ParentProcessId", "/FORMAT:CSV"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let cols: Vec<&str> = line.split(',').collect();
            if cols.len() < 3 {
                return None;
            }
            let ppid = cols[cols.len() - 2].trim().parse().ok()?;
            let pid = cols[cols.len() - 1].trim().parse().ok()?;
            Some((pid, ppid, pid))
        })
        .collect()
}

/// Read an environment variable as a path, if it is set and non-empty.
pub fn env_path(name: &str) -> Option<std::path::PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(std::path::PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::{format_command, run_captured};
    use std::path::Path;
    use std::time::{Duration, Instant};

    #[test]
    fn formats_program_and_args() {
        assert_eq!(
            format_command("cargo", &["fmt", "--check"]),
            "cargo fmt --check"
        );
    }

    #[cfg(unix)]
    #[test]
    fn captured_output_larger_than_a_pipe_finishes() {
        let output = run_captured(
            Path::new("."),
            "sh",
            &[
                "-c",
                "dd if=/dev/zero bs=1000 count=200 2>/dev/null | tr '\\0' 'x'",
            ],
            Instant::now() + Duration::from_secs(10),
            &[],
        )
        .expect("large captured output");
        assert_eq!(output.len(), 200_000);
    }

    #[cfg(unix)]
    #[test]
    fn leftover_child_holding_the_pipe_does_not_block_capture() {
        let started = Instant::now();
        let output = run_captured(
            Path::new("."),
            "sh",
            &["-c", "sleep 20 & echo leftover-done"],
            Instant::now() + Duration::from_secs(8),
            &[],
        )
        .expect("parent exit with a leftover child");
        assert!(
            output.contains("leftover-done"),
            "captured output was {output:?}"
        );
        assert!(
            started.elapsed() < Duration::from_secs(8),
            "capture waited on the leftover child for {:?}",
            started.elapsed()
        );
    }

    #[cfg(windows)]
    #[test]
    fn captured_output_larger_than_a_pipe_finishes() {
        let output = run_captured(
            Path::new("."),
            "powershell",
            &[
                "-NoProfile",
                "-Command",
                "[Console]::Out.Write(('x' * 200000))",
            ],
            Instant::now() + Duration::from_secs(15),
            &[],
        )
        .expect("large captured output");
        assert_eq!(output.trim_end().len(), 200_000);
    }
}
