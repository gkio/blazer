//! Running a script command.
//!
//! The script runs in its own process group so a timeout kills everything it
//! started. stdout and stderr share one pipe, keeping their relative order
//! (`osascript` sends `log` output to stderr). Only the tail of the output is
//! kept, since every mode presents either the first or the last lines.

use std::ffi::OsString;
use std::fmt::Write as _;
use std::io::{self, Read};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use nix::sys::signal::{Signal, killpg};
use nix::unistd::Pid;

#[derive(Debug, Clone)]
pub struct RunSpec {
    pub script: PathBuf,
    pub working_dir: PathBuf,
    pub arguments: Vec<String>,
    /// Appended to `PATH`: apps started by launchd get a minimal one.
    pub extra_path: Vec<PathBuf>,
    pub timeout: Duration,
    pub max_output_bytes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunResult {
    pub success: bool,
    pub timed_out: bool,
    /// Combined output with ANSI escapes removed.
    pub output: String,
}

impl RunResult {
    pub fn first_line(&self) -> Option<&str> {
        self.output.lines().map(str::trim).find(|l| !l.is_empty())
    }

    pub fn last_line(&self) -> Option<&str> {
        self.output.lines().map(str::trim).rfind(|l| !l.is_empty())
    }
}

/// Run to completion (or until the timeout).
pub fn run(spec: &RunSpec) -> io::Result<RunResult> {
    let mut command = command_for(&spec.script)?;
    let (mut reader, writer) = io::pipe()?;
    command
        .args(&spec.arguments)
        .current_dir(&spec.working_dir)
        .env("PATH", extended_path(&spec.extra_path))
        .stdin(Stdio::null())
        .stdout(writer.try_clone()?)
        .stderr(writer)
        .process_group(0);
    let mut child = command.spawn()?;
    // `command` holds the pipe's write ends; drop them so reading ends at EOF.
    drop(command);
    let group = Pid::from_raw(i32::try_from(child.id()).map_err(io::Error::other)?);

    let cap = spec.max_output_bytes;
    let collector = std::thread::spawn(move || read_tail(&mut reader, cap));
    let (done, exited) = mpsc::channel::<io::Result<ExitStatus>>();
    std::thread::spawn(move || {
        let _ = done.send(child.wait());
    });

    let (status, timed_out) = if let Ok(status) = exited.recv_timeout(spec.timeout) {
        (status?, false)
    } else {
        // The group may already be gone; nothing to do then.
        let _ = killpg(group, Signal::SIGKILL);
        (exited.recv().map_err(io::Error::other)??, true)
    };
    // Children that outlive the script may keep the pipe open; end them too.
    let _ = killpg(group, Signal::SIGKILL);
    let bytes = collector
        .join()
        .map_err(|_| io::Error::other("output reader panicked"))??;
    Ok(RunResult {
        success: status.success() && !timed_out,
        timed_out,
        output: strip_ansi(&String::from_utf8_lossy(&bytes)),
    })
}

/// Executable scripts run directly (the kernel honours the shebang);
/// others through the interpreter named in their shebang.
fn command_for(script: &Path) -> io::Result<Command> {
    let executable = std::fs::metadata(script)?.permissions().mode() & 0o111 != 0;
    if executable {
        return Ok(Command::new(script));
    }
    let mut first_line = String::new();
    io::BufRead::read_line(
        &mut io::BufReader::new(std::fs::File::open(script)?),
        &mut first_line,
    )?;
    let mut parts = first_line
        .strip_prefix("#!")
        .unwrap_or_default()
        .split_whitespace();
    let interpreter = parts.next().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::PermissionDenied,
            "script is not executable and has no shebang",
        )
    })?;
    let mut command = Command::new(interpreter);
    command.args(parts).arg(script);
    Ok(command)
}

fn extended_path(extra: &[PathBuf]) -> OsString {
    let current = std::env::var_os("PATH").unwrap_or_default();
    let paths = std::env::split_paths(&current).chain(extra.iter().cloned());
    std::env::join_paths(paths).unwrap_or(current)
}

/// Read to EOF, keeping only the last `cap` bytes.
fn read_tail(reader: &mut impl Read, cap: usize) -> io::Result<Vec<u8>> {
    let mut kept = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let n = match reader.read(&mut chunk) {
            Ok(0) => return Ok(kept),
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        kept.extend_from_slice(&chunk[..n]);
        if kept.len() > cap {
            kept.drain(..kept.len() - cap);
        }
    }
}

/// Remove ANSI escape sequences (CSI `ESC [ … final` and two-byte `ESC x`).
fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            out.push(c);
            continue;
        }
        if chars.next_if_eq(&'[').is_some() {
            // Parameters and intermediates, then one final byte in @..~.
            for c in chars.by_ref() {
                if ('@'..='~').contains(&c) {
                    break;
                }
            }
        } else {
            chars.next();
        }
    }
    out
}

/// RFC 3986 percent-encoding: everything but unreserved characters.
pub fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(byte));
        } else {
            // Writing to a String cannot fail.
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(dir: &Path, body: &str, executable: bool) -> PathBuf {
        let path = dir.join("s.sh");
        std::fs::write(&path, body).unwrap();
        let mode = if executable { 0o755 } else { 0o644 };
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
        path
    }

    fn spec(script: PathBuf, timeout: Duration) -> RunSpec {
        RunSpec {
            working_dir: script.parent().unwrap().to_owned(),
            script,
            arguments: vec!["one two".into()],
            extra_path: vec![],
            timeout,
            max_output_bytes: 1024,
        }
    }

    #[test]
    fn passes_arguments_and_merges_stderr() {
        let dir = tempfile::tempdir().unwrap();
        let s = script(
            dir.path(),
            "#!/bin/sh\necho \"arg:$1\"\necho err >&2\n",
            true,
        );
        let r = run(&spec(s, Duration::from_secs(5))).unwrap();
        assert_eq!(
            (r.success, r.first_line(), r.last_line()),
            (true, Some("arg:one two"), Some("err"))
        );
    }

    #[test]
    fn falls_back_to_shebang_when_not_executable() {
        let dir = tempfile::tempdir().unwrap();
        let s = script(dir.path(), "#!/bin/sh\necho ok\n", false);
        assert_eq!(
            run(&spec(s, Duration::from_secs(5))).unwrap().last_line(),
            Some("ok")
        );
    }

    #[test]
    fn non_zero_exit_is_failure() {
        let dir = tempfile::tempdir().unwrap();
        let s = script(dir.path(), "#!/bin/sh\necho bad\nexit 3\n", true);
        assert!(!run(&spec(s, Duration::from_secs(5))).unwrap().success);
    }

    #[test]
    fn timeout_kills_the_process_group() {
        let dir = tempfile::tempdir().unwrap();
        let s = script(dir.path(), "#!/bin/sh\nsleep 30 &\nsleep 30\n", true);
        let started = std::time::Instant::now();
        let r = run(&spec(s, Duration::from_millis(200))).unwrap();
        assert!(r.timed_out && started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn keeps_only_the_tail_of_long_output() {
        let dir = tempfile::tempdir().unwrap();
        let s = script(dir.path(), "#!/bin/sh\nseq 1 100000\n", true);
        let r = run(&spec(s, Duration::from_secs(10))).unwrap();
        assert_eq!(
            (r.output.len() <= 1024, r.last_line()),
            (true, Some("100000"))
        );
    }

    #[test]
    fn strips_ansi_colors() {
        assert_eq!(strip_ansi("\u{1b}[1;31mred\u{1b}[0m"), "red");
    }

    #[test]
    fn percent_encodes_reserved_characters() {
        assert_eq!(percent_encode("a b/é"), "a%20b%2F%C3%A9");
    }
}
