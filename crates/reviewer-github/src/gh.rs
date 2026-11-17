//! The `gh` CLI transport: spawns `gh api --include`, sends request bodies as JSON on stdin and
//! maps the printed HTTP response (status line, headers, body) onto [`Error`] variants.
//!
//! Verified `gh` behaviour (gh 2.95):
//! - `gh api graphql --input -` POSTs stdin verbatim, so `{"query": …, "variables": {…}}` keeps
//!   variable types intact (no `-f`/`-F` coercion).
//! - With `--include`, stdout carries `HTTP/2.0 <status>`, headers, a blank line and the body,
//!   even when gh exits 1 because of an HTTP error or GraphQL `errors`.
//! - No credentials at all: no stdout, exit code 4, stderr mentions `gh auth login`.
//! - Bad or expired token: HTTP 401 `Bad credentials`.
//! - Network failure: no stdout, stderr `error connecting to api.github.com`.
//! - A body read from stdin goes without a length unless a `Content-Length` header gives it;
//!   the upload host (W11) refuses it then (`HTTP 400: Bad Content-Length`).

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::error::{Error, Result};
use crate::transport::{HttpResponse, Method, Transport, interpret_response, snippet};

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(60);
/// A video can take a while on a slow connection.
const UPLOAD_TIMEOUT: Duration = Duration::from_secs(10 * 60);
const HOSTNAME: &str = "github.com";
/// GitHub's upload host. `gh api` sends the github.com login to it (it treats every
/// `*.github.com` host as github.com).
const UPLOAD_HOST: &str = "https://uploads.github.com";

#[derive(Debug, Clone)]
pub struct GhTransport {
    /// The PATH used to find `gh` and given to it. `None` inherits the process environment.
    path: Option<OsString>,
    timeout: Duration,
}

impl Default for GhTransport {
    fn default() -> Self {
        GhTransport {
            path: None,
            timeout: DEFAULT_TIMEOUT,
        }
    }
}

impl GhTransport {
    /// Uses the inherited PATH.
    pub fn new() -> Self {
        Self::default()
    }

    /// Uses `path` (e.g. the user's interactive-shell PATH) to find and run `gh`.
    pub fn with_path(path: impl Into<OsString>) -> Self {
        GhTransport {
            path: Some(path.into()),
            ..Self::default()
        }
    }

    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Locates the `gh` executable on the configured PATH.
    pub fn locate_gh(&self) -> Result<PathBuf> {
        let path = match &self.path {
            Some(p) => p.clone(),
            None => std::env::var_os("PATH").unwrap_or_default(),
        };
        std::env::split_paths(&path)
            .map(|dir| dir.join("gh"))
            .find(|candidate| is_executable(candidate))
            .ok_or(Error::GhMissing)
    }

    fn run(&self, args: &[&str], stdin: Option<Vec<u8>>) -> Result<GhOutput> {
        self.run_for(args, stdin, self.timeout)
    }

    fn run_for(
        &self,
        args: &[&str],
        stdin: Option<Vec<u8>>,
        timeout: Duration,
    ) -> Result<GhOutput> {
        let program = self.locate_gh()?;
        let mut cmd = Command::new(&program);
        cmd.args(args)
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .env("GH_SPINNER_DISABLED", "1")
            .env("NO_COLOR", "1")
            .env("CLICOLOR", "0")
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(path) = &self.path {
            cmd.env("PATH", path);
        }
        let mut child = cmd.spawn().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => Error::GhMissing,
            _ => Error::Spawn(e.to_string()),
        })?;

        let writer = match (stdin, child.stdin.take()) {
            (Some(bytes), Some(mut pipe)) => Some(std::thread::spawn(move || {
                // gh reads the whole body before sending; a broken pipe surfaces as gh's own error.
                let _ = pipe.write_all(&bytes);
            })),
            _ => None,
        };
        let stdout = read_in_background(child.stdout.take());
        let stderr = read_in_background(child.stderr.take());

        let deadline = Instant::now() + timeout;
        let mut nap = Duration::from_millis(2);
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() >= deadline => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(Error::Timeout(timeout));
                }
                Ok(None) => {
                    std::thread::sleep(nap);
                    nap = (nap * 2).min(Duration::from_millis(25));
                }
                Err(e) => return Err(Error::Spawn(e.to_string())),
            }
        };
        if let Some(w) = writer {
            let _ = w.join();
        }
        Ok(GhOutput {
            code: status.code(),
            stdout: stdout.join().unwrap_or_default(),
            stderr: stderr.join().unwrap_or_default(),
        })
    }
}

struct GhOutput {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn read_in_background<R: Read + Send + 'static>(
    pipe: Option<R>,
) -> std::thread::JoinHandle<String> {
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut p) = pipe {
            let _ = p.read_to_end(&mut buf);
        }
        String::from_utf8_lossy(&buf).into_owned()
    })
}

fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

impl Transport for GhTransport {
    fn graphql(&self, query: &str, variables: &Value) -> Result<Value> {
        let body = json!({ "query": query, "variables": variables });
        let bytes = serde_json::to_vec(&body).map_err(|e| Error::InvalidInput(e.to_string()))?;
        let out = self.run(
            &[
                "api",
                "graphql",
                "--hostname",
                HOSTNAME,
                "--include",
                "--input",
                "-",
            ],
            Some(bytes),
        )?;
        interpret_output(out, true)
    }

    fn rest(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value> {
        let path = path.trim_start_matches('/');
        let mut args = vec![
            "api",
            "--hostname",
            HOSTNAME,
            "--include",
            "--method",
            method.as_str(),
            path,
        ];
        let stdin = match body {
            Some(b) => {
                args.extend(["--input", "-"]);
                Some(serde_json::to_vec(b).map_err(|e| Error::InvalidInput(e.to_string()))?)
            }
            None => None,
        };
        let out = self.run(&args, stdin)?;
        interpret_output(out, false)
    }

    fn upload(&self, path: &str, bytes: &[u8]) -> Result<Value> {
        let url = format!("{UPLOAD_HOST}/{}", path.trim_start_matches('/'));
        // The upload host refuses a body without a length (`Bad Content-Length`), and gh can't
        // tell one read from stdin: it takes it from this header.
        let length = format!("Content-Length: {}", bytes.len());
        let args = [
            "api",
            "--include",
            "--method",
            "POST",
            "--header",
            "Content-Type: application/octet-stream",
            "--header",
            &length,
            "--input",
            "-",
            &url,
        ];
        let out = self.run_for(
            &args,
            Some(bytes.to_vec()),
            UPLOAD_TIMEOUT.max(self.timeout),
        )?;
        interpret_output(out, false)
    }
}

fn interpret_output(out: GhOutput, graphql: bool) -> Result<Value> {
    if let Some(response) = parse_included(&out.stdout) {
        return interpret_response(&response, graphql);
    }
    let stderr = out.stderr.trim().to_owned();
    let lower = stderr.to_ascii_lowercase();
    if out.code == Some(4) || lower.contains("gh auth login") || lower.contains("not logged in") {
        return Err(Error::NotAuthenticated {
            message: first_line(&stderr),
        });
    }
    if is_network_failure(&lower) {
        return Err(Error::Offline {
            message: first_line(&stderr),
        });
    }
    if out.code == Some(0) {
        return Err(Error::malformed(
            "gh printed no HTTP response",
            snippet(&out.stdout),
        ));
    }
    Err(Error::Gh {
        code: out.code,
        stderr,
    })
}

fn is_network_failure(stderr: &str) -> bool {
    [
        "error connecting to",
        "dial tcp",
        "no such host",
        "could not resolve host",
        "connection refused",
        "network is unreachable",
        "i/o timeout",
        "tls handshake timeout",
        "connection reset",
        "unexpected eof",
    ]
    .iter()
    .any(|needle| stderr.contains(needle))
}

fn first_line(text: &str) -> String {
    text.lines().next().unwrap_or("").trim().to_owned()
}

/// Parses `gh api --include` output: `HTTP/x <status> <reason>`, headers, blank line, body.
fn parse_included(stdout: &str) -> Option<HttpResponse> {
    let text = stdout.trim_start_matches('\u{feff}');
    if !text.starts_with("HTTP/") {
        return None;
    }
    let (head, body) = match text.find("\r\n\r\n") {
        Some(i) => (&text[..i], &text[i + 4..]),
        None => match text.find("\n\n") {
            Some(i) => (&text[..i], &text[i + 2..]),
            None => (text, ""),
        },
    };
    let mut lines = head.lines();
    let status = lines.next()?.split_whitespace().nth(1)?.parse().ok()?;
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        .collect();
    Some(HttpResponse {
        status,
        headers,
        body: body.to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_included_output() {
        let r = parse_included(
            "HTTP/2.0 404 Not Found\nX-Ratelimit-Remaining: 10\n\n{\"message\":\"Not Found\"}",
        )
        .unwrap();
        assert_eq!(r.status, 404);
        assert_eq!(r.header("x-ratelimit-remaining"), Some("10"));
        assert_eq!(r.body, "{\"message\":\"Not Found\"}");
    }

    #[test]
    fn missing_gh_on_empty_path() {
        let t = GhTransport::with_path("");
        assert_eq!(t.locate_gh(), Err(Error::GhMissing));
    }
}
