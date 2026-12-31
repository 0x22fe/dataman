//! Process helpers with a deadline and process-tree cleanup.

use std::io::{self, Read};
use std::path::Path;
use std::process::{Command, Stdio};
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
    let mut stdout_buf = Vec::new();
    let mut stderr_buf = Vec::new();
    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();

    loop {
        if Instant::now() >= deadline {
            kill_tree(&mut child);
            let _ = child.wait();
            return Err(ProcessError::Timeout {
                command: command_text,
            });
        }
        match child.try_wait()? {
            Some(status) => {
                if let Some(pipe) = stdout_pipe.as_mut() {
                    pipe.read_to_end(&mut stdout_buf)?;
                }
                if let Some(pipe) = stderr_pipe.as_mut() {
                    pipe.read_to_end(&mut stderr_buf)?;
                }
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

fn kill_tree(child: &mut std::process::Child) {
    let pid = child.id();
    #[cfg(unix)]
    {
        let _ = Command::new("kill")
            .args(["-TERM", &format!("-{pid}")])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        thread::sleep(Duration::from_millis(200));
        let _ = Command::new("kill")
            .args(["-KILL", &format!("-{pid}")])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(windows)]
    {
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    let _ = child.kill();
}

/// Read an environment variable as a path, if it is set and non-empty.
pub fn env_path(name: &str) -> Option<std::path::PathBuf> {
    std::env::var_os(name)
        .filter(|value| !value.is_empty())
        .map(std::path::PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::format_command;

    #[test]
    fn formats_program_and_args() {
        assert_eq!(
            format_command("cargo", &["fmt", "--check"]),
            "cargo fmt --check"
        );
    }
}
