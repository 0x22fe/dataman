//! Process helpers with a deadline and process-tree cleanup.

use std::collections::{HashMap, HashSet};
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
    configure_process_group(&mut command, capture);
    if capture {
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
    }

    let mut child = command.spawn()?;
    let root = child.id();
    let mut known = KnownTree::new(root);
    let stdout_rx = spawn_drain(child.stdout.take());
    let stderr_rx = spawn_drain(child.stderr.take());
    let mut last_snapshot = Instant::now()
        .checked_sub(Duration::from_secs(1))
        .unwrap_or_else(Instant::now);

    loop {
        if Instant::now() >= deadline {
            known.stop(&mut child);
            return Err(ProcessError::Timeout {
                command: command_text,
            });
        }
        if snapshot_due(last_snapshot) {
            known.remember();
            last_snapshot = Instant::now();
        }
        match child.try_wait()? {
            Some(status) => {
                // cargo-nextest and each test run in their own process groups
                // and inherit the captured pipes. Killing only the parent
                // leaves those writers alive, and the drain never sees EOF.
                // Windows also keeps a dead parent's pid on surviving children,
                // so one snapshot after exit still finds those leftovers.
                known.remember();
                known.stop(&mut child);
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

fn snapshot_due(last_snapshot: Instant) -> bool {
    let interval = if cfg!(windows) {
        Duration::from_millis(400)
    } else {
        Duration::from_millis(50)
    };
    last_snapshot.elapsed() >= interval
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

fn configure_process_group(command: &mut Command, capture: bool) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let _ = capture;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let mut flags = CREATE_NEW_PROCESS_GROUP;
        if capture {
            // A captured PowerShell write must use the pipe, not a new console.
            flags |= CREATE_NO_WINDOW;
        }
        command.creation_flags(flags);
    }
}

/// One live process from a snapshot.
#[derive(Clone, Debug, Eq, PartialEq)]
struct ProcInfo {
    pid: u32,
    ppid: u32,
    pgid: u32,
    start: u64,
}

/// Descendants recorded while a command runs, keyed by pid and start identity.
struct KnownTree {
    root: u32,
    pids: HashMap<u32, u64>,
    pgids: HashSet<u32>,
    stopped: bool,
}

impl KnownTree {
    fn new(root: u32) -> Self {
        let mut tree = Self {
            root,
            pids: HashMap::new(),
            pgids: HashSet::new(),
            stopped: false,
        };
        tree.remember();
        tree
    }

    fn remember(&mut self) {
        let snapshot = process_snapshot();
        self.remember_from(&snapshot);
    }

    fn remember_from(&mut self, snapshot: &[ProcInfo]) {
        if let Some(root) = snapshot.iter().find(|proc| proc.pid == self.root) {
            // A reused pid is a different process. Keep the original start so
            // cleanup cannot kill the GitHub Actions shell or another stranger.
            if self.start_is_current(self.root, root.start) {
                self.pids.insert(root.pid, root.start);
                if root.pgid > 1 {
                    self.pgids.insert(root.pgid);
                }
            }
        } else {
            self.pids.entry(self.root).or_insert(0);
            self.pgids.insert(self.root);
        }

        let mut changed = true;
        while changed {
            changed = false;
            for proc in snapshot {
                if proc.pid <= 1 || !self.start_is_current(proc.pid, proc.start) {
                    continue;
                }
                let parent_known = self.pids.get(&proc.ppid).is_some_and(|start| {
                    *start != 0 && parent_start_matches(snapshot, proc.ppid, *start)
                });
                let self_known = self
                    .pids
                    .get(&proc.pid)
                    .is_some_and(|start| *start == proc.start);
                let group_known = proc.pgid > 1 && self.pgids.contains(&proc.pgid);
                if !(self_known || parent_known || group_known) {
                    continue;
                }
                if self.pids.get(&proc.pid) != Some(&proc.start) {
                    self.pids.insert(proc.pid, proc.start);
                    changed = true;
                }
                if proc.pgid > 1 && self.pgids.insert(proc.pgid) {
                    changed = true;
                }
            }
        }
    }

    fn start_is_current(&self, pid: u32, start: u64) -> bool {
        !matches!(
            self.pids.get(&pid).copied(),
            Some(recorded) if recorded != 0 && recorded != start
        )
    }

    fn stop(&mut self, child: &mut Child) {
        if self.stopped {
            let _ = child.kill();
            let _ = child.wait();
            return;
        }
        self.stopped = true;
        let live = process_snapshot();
        let self_pid = std::process::id();
        for (pid, start) in &self.pids {
            if *pid != self_pid && identity_matches(&live, *pid, *start) {
                signal_pid(*pid, false);
            }
        }
        for pgid in &self.pgids {
            if *pgid != self_pid && group_still_ours(&live, &self.pids, *pgid) {
                signal_group(*pgid, false);
            }
        }
        thread::sleep(Duration::from_millis(200));
        let live = process_snapshot();
        for (pid, start) in &self.pids {
            if *pid != self_pid && identity_matches(&live, *pid, *start) {
                signal_pid(*pid, true);
            }
        }
        for pgid in &self.pgids {
            if *pgid != self_pid && group_still_ours(&live, &self.pids, *pgid) {
                signal_group(*pgid, true);
            }
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn parent_start_matches(snapshot: &[ProcInfo], ppid: u32, recorded: u64) -> bool {
    snapshot
        .iter()
        .find(|proc| proc.pid == ppid)
        .is_none_or(|proc| proc.start == recorded)
}

fn identity_matches(snapshot: &[ProcInfo], pid: u32, start: u64) -> bool {
    // A zero start means the pid was never confirmed. Do not kill whoever holds
    // that pid now; a reused pid would be an unrelated process.
    start != 0
        && snapshot
            .iter()
            .any(|proc| proc.pid == pid && proc.start == start)
}

fn group_still_ours(snapshot: &[ProcInfo], known: &HashMap<u32, u64>, pgid: u32) -> bool {
    snapshot.iter().any(|proc| {
        proc.pgid == pgid
            && known
                .get(&proc.pid)
                .is_some_and(|start| *start != 0 && *start == proc.start)
    })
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

fn process_snapshot() -> Vec<ProcInfo> {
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
fn linux_process_snapshot() -> Vec<ProcInfo> {
    let mut rows = Vec::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return rows;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(pid) = name.to_str().and_then(|text| text.parse::<u32>().ok()) else {
            continue;
        };
        if let Some(info) = linux_proc_info(pid) {
            rows.push(info);
        }
    }
    rows
}

#[cfg(target_os = "linux")]
fn linux_proc_info(pid: u32) -> Option<ProcInfo> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    parse_linux_stat(pid, &stat)
}

/// Parse `/proc/<pid>/stat` into parent, group and start time.
#[cfg(any(test, target_os = "linux"))]
fn parse_linux_stat(pid: u32, stat: &str) -> Option<ProcInfo> {
    let after_comm = stat.rsplit_once(')')?.1;
    let mut parts = after_comm.split_whitespace();
    let _state = parts.next()?;
    let ppid = parts.next()?.parse().ok()?;
    let pgid = parts.next()?.parse().ok()?;
    let start = parts.nth(16)?.parse().ok()?;
    Some(ProcInfo {
        pid,
        ppid,
        pgid,
        start,
    })
}

#[cfg(all(unix, not(target_os = "linux")))]
fn ps_process_snapshot() -> Vec<ProcInfo> {
    let output = Command::new("ps")
        .args(["-axo", "pid=,ppid=,pgid=,lstart="])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(parse_ps_line)
        .collect()
}

/// Parse one `ps -axo pid=,ppid=,pgid=,lstart=` line.
#[cfg(any(test, all(unix, not(target_os = "linux"))))]
fn parse_ps_line(line: &str) -> Option<ProcInfo> {
    let mut parts = line.split_whitespace();
    let pid = parts.next()?.parse().ok()?;
    let ppid = parts.next()?.parse().ok()?;
    let pgid = parts.next()?.parse().ok()?;
    let start = parts.fold(0_u64, |hash, part| {
        hash.wrapping_mul(16777619).wrapping_add(fnv(part))
    });
    Some(ProcInfo {
        pid,
        ppid,
        pgid,
        start,
    })
}

#[cfg(any(test, all(unix, not(target_os = "linux"))))]
fn fnv(text: &str) -> u64 {
    text.bytes().fold(0xcbf29ce484222325, |hash, byte| {
        hash.wrapping_mul(0x100000001b3)
            .wrapping_add(u64::from(byte))
    })
}

#[cfg(windows)]
fn windows_process_snapshot() -> Vec<ProcInfo> {
    use std::fs::File;
    use std::os::windows::process::CommandExt;
    use std::sync::atomic::{AtomicU64, Ordering};

    // A piped PowerShell can leave conhost holding the pipe after PowerShell
    // exits, and `Command::output` then waits forever. Write the snapshot to a
    // file and bound the wait so a stuck scan cannot stall capture.
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "dataman-xtask-procs-{}-{seq}.txt",
        std::process::id()
    ));
    let Ok(file) = File::create(&path) else {
        return Vec::new();
    };
    let program = windows_scan_program();
    let mut command = Command::new(program);
    command
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "$ProgressPreference='SilentlyContinue'; Get-CimInstance -ClassName Win32_Process | ForEach-Object { '{0} {1} {2}' -f $_.ProcessId, $_.ParentProcessId, $(if ($_.CreationDate) { $_.CreationDate.ToFileTimeUtc() } else { 0 }) }",
        ])
        .stdin(Stdio::null())
        .stdout(file)
        .stderr(Stdio::null());
    const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut flags = CREATE_NEW_PROCESS_GROUP;
    // Windows PowerShell 5.1 exits when SetConsoleTitle fails with no console.
    // That failure can break the GitHub Actions `pwsh` step. `pwsh` ignores it,
    // so the scan can run with CREATE_NO_WINDOW. A `powershell` fallback keeps
    // a console so the same title update can succeed.
    if program == "pwsh" {
        flags |= CREATE_NO_WINDOW;
    }
    command.creation_flags(flags);
    let Ok(mut child) = command.spawn() else {
        let _ = std::fs::remove_file(&path);
        return Vec::new();
    };
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
            Ok(None) => thread::sleep(Duration::from_millis(20)),
            Err(_) => break,
        }
    }
    let bytes = std::fs::read(&path).unwrap_or_default();
    let _ = std::fs::remove_file(&path);
    decode_windows_stdout(&bytes)
        .lines()
        .filter_map(parse_windows_process_line)
        .collect()
}

/// Program used for the Windows process scan.
///
/// GitHub Actions runs `verify-hook` in `pwsh`. Windows PowerShell 5.1 treats
/// "No process is on the other end of the pipe" while setting the console title
/// as a terminating error, and that can stop the step before the first hook.
/// `pwsh` ignores the failed title update. Use `powershell` only when `pwsh` is
/// not on `PATH`.
#[cfg(windows)]
fn windows_scan_program() -> &'static str {
    static PROGRAM: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    PROGRAM.get_or_init(|| {
        if program_on_path("pwsh") {
            "pwsh"
        } else {
            "powershell"
        }
    })
}

/// True when `name` or `name.exe` is a file on `PATH`.
#[cfg(windows)]
fn program_on_path(name: &str) -> bool {
    let Some(paths) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&paths)
        .any(|dir| dir.join(format!("{name}.exe")).is_file() || dir.join(name).is_file())
}

/// Decode PowerShell or WMIC stdout, including UTF-16 LE.
#[cfg(any(test, windows))]
fn decode_windows_stdout(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes[0] == 0xff && bytes[1] == 0xfe {
        let units: Vec<u16> = bytes[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|chunk| u16::from_le_bytes(*chunk))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    if bytes.len() >= 4
        && bytes
            .iter()
            .skip(1)
            .step_by(2)
            .take(8)
            .all(|byte| *byte == 0)
    {
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|chunk| u16::from_le_bytes(*chunk))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

/// Parse one `pid ppid start` line from the Windows process snapshot.
#[cfg(any(test, windows))]
fn parse_windows_process_line(line: &str) -> Option<ProcInfo> {
    let mut parts = line.split_whitespace();
    let pid = parts.next()?.parse().ok()?;
    let ppid = parts.next()?.parse().ok()?;
    let start = parts.next()?.parse().ok()?;
    Some(ProcInfo {
        pid,
        ppid,
        pgid: pid,
        start,
    })
}

/// Read an environment variable as a path, if it is set and non-empty.
pub fn env_path(name: &str) -> Option<std::path::PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(std::path::PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::{
        KnownTree, ProcInfo, decode_windows_stdout, format_command, parse_linux_stat,
        parse_ps_line, parse_windows_process_line, run_captured,
    };
    use std::collections::{HashMap, HashSet};
    use std::path::Path;
    use std::time::{Duration, Instant};

    fn empty_tree(root: u32) -> KnownTree {
        KnownTree {
            root,
            pids: HashMap::new(),
            pgids: HashSet::new(),
            stopped: false,
        }
    }

    fn proc(pid: u32, ppid: u32, start: u64) -> ProcInfo {
        ProcInfo {
            pid,
            ppid,
            pgid: pid,
            start,
        }
    }

    #[test]
    fn reused_root_pid_is_not_adopted() {
        let mut tree = empty_tree(40);
        tree.remember_from(&[proc(40, 1, 100), proc(41, 40, 101)]);
        tree.remember_from(&[proc(40, 1, 200), proc(42, 40, 201)]);
        assert_eq!(tree.pids.get(&40), Some(&100));
        assert_eq!(tree.pids.get(&41), Some(&101));
        assert!(!tree.pids.contains_key(&42));
    }

    #[test]
    fn leftover_child_is_kept_after_the_parent_exits() {
        let mut tree = empty_tree(40);
        tree.remember_from(&[proc(40, 1, 100)]);
        tree.remember_from(&[proc(41, 40, 101)]);
        assert_eq!(tree.pids.get(&41), Some(&101));
    }

    #[test]
    fn reused_child_pid_keeps_the_original_start() {
        let mut tree = empty_tree(40);
        tree.remember_from(&[proc(40, 1, 100), proc(41, 40, 101)]);
        tree.remember_from(&[proc(40, 1, 100), proc(41, 7, 300)]);
        assert_eq!(tree.pids.get(&41), Some(&101));
    }

    #[test]
    fn formats_program_and_args() {
        assert_eq!(
            format_command("cargo", &["fmt", "--check"]),
            "cargo fmt --check"
        );
    }

    #[test]
    fn linux_stat_keeps_start_time_after_a_comm_with_spaces() {
        let stat = "42 (name with ) paren) S 7 42 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 0 99";
        let info = parse_linux_stat(42, stat).expect("stat");
        assert_eq!(info.ppid, 7);
        assert_eq!(info.pgid, 42);
        assert_eq!(info.start, 99);
    }

    #[test]
    fn ps_line_keeps_pid_parent_and_group() {
        let info = parse_ps_line("  10  1  10 Wed Jan  1 04:00:00 2027").expect("ps");
        assert_eq!(info.pid, 10);
        assert_eq!(info.ppid, 1);
        assert_eq!(info.pgid, 10);
        assert_ne!(info.start, 0);
    }

    #[test]
    fn windows_process_line_reads_pid_parent_and_start() {
        let info = parse_windows_process_line("15 4 99").expect("windows process");
        assert_eq!(info.pid, 15);
        assert_eq!(info.ppid, 4);
        assert_eq!(info.start, 99);
    }

    #[test]
    fn utf16_process_output_decodes() {
        let mut bytes = vec![0xff, 0xfe];
        for unit in "15 4 99".encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(decode_windows_stdout(&bytes).trim(), "15 4 99");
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
                "-NonInteractive",
                "-Command",
                "$out=[Console]::OpenStandardOutput(); $buf=New-Object byte[] 200000; for ($i=0; $i -lt 200000; $i++) { $buf[$i]=120 }; $out.Write($buf,0,200000)",
            ],
            Instant::now() + Duration::from_secs(15),
            &[],
        )
        .expect("large captured output");
        assert_eq!(output.len(), 200_000);
        assert!(output.bytes().all(|byte| byte == b'x'));
    }

    #[cfg(windows)]
    #[test]
    fn leftover_child_holding_the_pipe_does_not_block_capture() {
        let started = Instant::now();
        let output = run_captured(
            Path::new("."),
            "powershell",
            &[
                "-NoProfile",
                "-NonInteractive",
                "-Command",
                "Start-Process -NoNewWindow -FilePath ping -ArgumentList '-n','25','127.0.0.1' | Out-Null; [Console]::Out.Write('leftover-done')",
            ],
            Instant::now() + Duration::from_secs(12),
            &[],
        )
        .expect("parent exit with a leftover child");
        assert!(
            output.contains("leftover-done"),
            "captured output was {output:?}"
        );
        assert!(
            started.elapsed() < Duration::from_secs(12),
            "capture waited on the leftover child for {:?}",
            started.elapsed()
        );
    }
}
