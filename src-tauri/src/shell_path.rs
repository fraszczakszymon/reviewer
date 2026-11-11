//! PATH enrichment, following the orchestrator app's approach.
//!
//! macOS gives a Finder-launched `.app` a minimal PATH without `/opt/homebrew/bin`, `~/.local/bin`
//! and the like, so `gh`, `git` and editor CLIs wouldn't resolve. We capture the PATH of the user's
//! interactive login shell (which sees `~/.zprofile`, `~/.zshrc`, asdf, …), then append the
//! inherited PATH and the standard macOS bin directories. Computed once per process.
//!
//! Differences from the orchestrator: the PATH is read with `printenv` between markers, so rc-file
//! output and non-POSIX shells (fish) don't garble it, and a hung rc file can't block startup.

use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::OnceLock;
use std::sync::mpsc;
use std::time::Duration;

const START: &str = "__REVIEWER_PATH_START__";
const END: &str = "__REVIEWER_PATH_END__";
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(5);

const STANDARD_DIRS: &[&str] = &[
    "/opt/homebrew/bin",
    "/opt/homebrew/sbin",
    "/usr/local/bin",
    "/usr/local/sbin",
    "/opt/local/bin",
    "/usr/bin",
    "/bin",
    "/usr/sbin",
    "/sbin",
];

/// The PATH every process the app spawns resolves its program on.
pub fn enriched_path() -> String {
    static ENRICHED: OnceLock<String> = OnceLock::new();
    ENRICHED
        .get_or_init(|| {
            let shell = capture_shell_path();
            let inherited = std::env::var("PATH").ok();
            let standard = STANDARD_DIRS.join(":");
            merge([
                shell.as_deref(),
                inherited.as_deref(),
                Some(standard.as_str()),
            ])
        })
        .clone()
}

/// Joins colon-separated PATHs in order, dropping empty entries and duplicates.
fn merge<'a>(paths: impl IntoIterator<Item = Option<&'a str>>) -> String {
    let mut dirs: Vec<&str> = Vec::new();
    for dir in paths.into_iter().flatten().flat_map(|path| path.split(':')) {
        if !dir.is_empty() && !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs.join(":")
}

fn capture_shell_path() -> Option<String> {
    let shell = std::env::var("SHELL")
        .ok()
        .filter(|shell| !shell.is_empty())
        .unwrap_or_else(|| "/bin/zsh".into());
    let script = format!("echo {START}; /usr/bin/printenv PATH; echo {END}");
    let mut child = Command::new(shell)
        .args(["-l", "-i", "-c", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let stdout = child.stdout.take()?;

    // Read on a helper thread so a shell that never exits (or a background job holding stdout)
    // can't block us past the timeout; the PATH is sent as soon as the end marker shows up.
    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = sender.send(extract(
            BufReader::new(stdout).lines().map_while(Result::ok),
        ));
    });
    let path = receiver.recv_timeout(CAPTURE_TIMEOUT).ok().flatten();
    let _ = child.kill();
    let _ = child.wait();
    path
}

/// The line between the markers, ignoring anything rc files print around them.
fn extract(lines: impl Iterator<Item = String>) -> Option<String> {
    let mut lines = lines.skip_while(|line| line.trim() != START).skip(1);
    let path = lines.next()?.trim().to_string();
    let closed = lines.next().is_some_and(|line| line.trim() == END);
    (closed && !path.is_empty()).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> impl Iterator<Item = String> + '_ {
        text.lines().map(str::to_string)
    }

    #[test]
    fn extracts_the_path_between_markers_ignoring_rc_noise() {
        let output = format!("Welcome!\n{START}\n/a/bin:/usr/bin\n{END}\nbye\n");
        assert_eq!(extract(lines(&output)), Some("/a/bin:/usr/bin".into()));
        assert_eq!(extract(lines("no markers here")), None);
        assert_eq!(extract(lines(&format!("{START}\n/a/bin"))), None);
    }

    #[test]
    fn merges_paths_in_order_without_duplicates() {
        assert_eq!(
            merge([Some("/a:/b"), None, Some("/b::/c"), Some("/a")]),
            "/a:/b:/c"
        );
    }
}
