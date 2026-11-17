//! Contract tests for the PAT transport: the recorded responses under `tests/fixtures` (the same
//! sanitized ones the `gh` contract tests replay) are served by a stub HTTP server on 127.0.0.1
//! and read through the real `PatTransport` and `Client`. They cover request shape (bearer
//! token, endpoints), parsing, pagination, and the error mapping. No real GitHub.

use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::thread;

use reviewer_github::*;
use serde_json::{Value, json};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");
const TOKEN: &str = "github_pat_synthetic_0000abcd";

#[derive(Debug, Clone)]
struct Recorded {
    request_line: String,
    headers: Vec<(String, String)>,
    body: String,
}

impl Recorded {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap()
    }
}

/// A stub GitHub: answers the nth request with the nth queued fixture and records what it got.
struct Stub {
    base_url: String,
    requests: Arc<Mutex<Vec<Recorded>>>,
}

impl Stub {
    fn serving(fixtures: &[&str]) -> Stub {
        let responses: Vec<String> = fixtures.iter().map(|f| raw_response(f)).collect();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base_url = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&requests);
        thread::spawn(move || {
            let mut queue = responses.into_iter();
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let recorded = read_request(&mut stream);
                log.lock().unwrap().push(recorded);
                let reply = queue.next().unwrap_or_else(|| {
                    "HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into()
                });
                let _ = stream.write_all(reply.as_bytes());
                let _ = stream.flush();
            }
        });
        Stub { base_url, requests }
    }

    fn client(&self) -> Client<PatTransport> {
        Client::new(PatTransport::with_base_url(TOKEN, &self.base_url).unwrap())
    }

    fn requests(&self) -> Vec<Recorded> {
        self.requests.lock().unwrap().clone()
    }
}

/// A `gh api --include` fixture as an HTTP/1.1 response with an exact length.
fn raw_response(fixture: &str) -> String {
    let text = fs::read_to_string(Path::new(FIXTURES).join(fixture))
        .unwrap_or_else(|e| panic!("fixture {fixture}: {e}"));
    let (head, body) = text.split_once("\n\n").unwrap_or((&text, ""));
    let mut lines = head.lines();
    let status = lines
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .to_owned();
    let mut out = format!("HTTP/1.1 {status} Fixture\r\n");
    for line in lines {
        if !line.to_ascii_lowercase().starts_with("content-length") {
            out.push_str(line);
            out.push_str("\r\n");
        }
    }
    out.push_str(&format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    ));
    out
}

fn read_request(stream: &mut TcpStream) -> Recorded {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let (head_end, length) = loop {
        let n = stream.read(&mut chunk).unwrap_or(0);
        buf.extend_from_slice(&chunk[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..i]).to_ascii_lowercase();
            let length = head
                .lines()
                .find_map(|l| l.strip_prefix("content-length:"))
                .and_then(|v| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            break (i + 4, length);
        }
        if n == 0 {
            break (buf.len(), 0);
        }
    };
    while buf.len() < head_end + length {
        let n = stream.read(&mut chunk).unwrap_or(0);
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let head = String::from_utf8_lossy(&buf[..head_end.saturating_sub(4)]).into_owned();
    let mut lines = head.lines();
    let request_line = lines.next().unwrap_or("").to_owned();
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        .collect();
    let body = String::from_utf8_lossy(&buf[head_end.min(buf.len())..]).into_owned();
    Recorded {
        request_line,
        headers,
        body,
    }
}

fn repo() -> RepoRef {
    RepoRef::new("acme", "widgets")
}

fn pr() -> PrRef {
    repo().pr(101)
}

#[test]
fn graphql_goes_to_the_graphql_endpoint_with_a_bearer_token() {
    let stub = Stub::serving(&["r1_viewer.http"]);
    let viewer = stub.client().viewer().unwrap();
    assert!(!viewer.login.is_empty());
    let requests = stub.requests();
    assert_eq!(requests[0].request_line, "POST /graphql HTTP/1.1");
    assert_eq!(
        requests[0].header("authorization"),
        Some(format!("Bearer {TOKEN}").as_str())
    );
    let body = requests[0].json();
    assert!(body["query"].as_str().unwrap().contains("viewer"));
    assert!(body["variables"].is_object());
}

#[test]
fn rest_uses_method_path_and_json_body() {
    let stub = Stub::serving(&["rest_not_found.http", "w8_comment.http"]);
    let transport = PatTransport::with_base_url(TOKEN, &stub.base_url).unwrap();
    let err = transport
        .rest(Method::Get, "/repos/acme/widgets/pulls/1", None)
        .unwrap_err();
    assert!(matches!(err, Error::NotFound { .. }), "{err:?}");
    let _ = transport.rest(
        Method::Patch,
        "repos/acme/widgets/issues/comments/1",
        Some(&json!({"body": "hi"})),
    );
    let requests = stub.requests();
    assert_eq!(
        requests[0].request_line,
        "GET /repos/acme/widgets/pulls/1 HTTP/1.1"
    );
    assert!(
        requests[1]
            .request_line
            .starts_with("PATCH /repos/acme/widgets/issues/comments/1")
    );
    assert_eq!(requests[1].json(), json!({"body": "hi"}));
}

#[test]
fn uploads_post_the_files_bytes_with_the_token() {
    let stub = Stub::serving(&["w11_upload.http"]);
    let bytes = b"synthetic image bytes";
    let uploaded = stub
        .client()
        .upload_attachment(
            &UploadAttachment {
                repository_database_id: 900001,
                name: "shot.png".into(),
                content_type: "image/png".into(),
                bytes: bytes.len() as u64,
            },
            bytes,
        )
        .unwrap();
    assert!(
        uploaded
            .url
            .starts_with("https://github.com/user-attachments/assets/")
    );
    let requests = stub.requests();
    assert_eq!(
        requests[0].request_line,
        "POST /user-attachments/assets?name=shot.png&content_type=image%2Fpng&repository_id=900001 HTTP/1.1"
    );
    assert_eq!(
        requests[0].header("authorization"),
        Some(format!("Bearer {TOKEN}").as_str())
    );
    assert_eq!(
        requests[0].header("content-type"),
        Some("application/octet-stream")
    );
    assert_eq!(requests[0].body.as_bytes(), bytes);
}

#[test]
fn debug_output_hides_the_token() {
    let transport = PatTransport::new(TOKEN).unwrap();
    assert!(!format!("{transport:?}").contains(TOKEN));
}

#[test]
fn r2_repository_parses() {
    let stub = Stub::serving(&["r2_repository.http"]);
    let info = stub.client().repository(&repo()).unwrap();
    assert!(!info.id.is_empty());
}

#[test]
fn r3_follows_cursors_across_pages() {
    let stub = Stub::serving(&["r3_page1.http", "r3_page2.http"]);
    let prs = stub.client().open_pull_requests(&repo()).unwrap();
    assert_eq!(prs.len(), 5);
    let requests = stub.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].json()["variables"]["after"], Value::Null);
    assert_ne!(requests[1].json()["variables"]["after"], Value::Null);
}

#[test]
fn r7_threads_paginate_both_levels() {
    let stub = Stub::serving(&[
        "r7_threads_page1.http",
        "r7_threads_page2.http",
        "r7_thread_comments_page2.http",
    ]);
    // The `gh` contract test replays the same recording in the same order.
    let threads = stub.client().review_threads(&pr()).unwrap();
    assert!(!threads.is_empty());
    assert!(stub.requests().len() >= 2);
}

#[test]
fn reads_r4_to_r11_parse() {
    let stub = Stub::serving(&[
        "r4_search.http",
        "r5_poll_partial.http",
        "r6_details.http",
        "r8_reviews.http",
        "r9_comments.http",
        "r10_no_pending.http",
        "r11_ci_partial.http",
    ]);
    let client = stub.client();
    client
        .search_pull_requests(&repo(), SearchFilter::ReviewRequested)
        .unwrap();
    let polls = client
        .poll_pull_requests(&[pr(), repo().pr(102), repo().pr(999)])
        .unwrap();
    assert_eq!(polls.len(), 3);
    client.pull_request_details(&pr()).unwrap();
    client.reviews(&pr()).unwrap();
    client.conversation_comments(&pr()).unwrap();
    assert!(client.pending_review(&pr()).unwrap().is_none());
    client.ci_status(&[pr()]).unwrap();
}

#[test]
fn writes_go_through_the_token_and_reach_the_observer() {
    let stub = Stub::serving(&["w8_comment.http"]);
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let client = stub.client().with_write_observer(Arc::new(
        move |request: &WriteRequest, outcome: WriteOutcome<'_>| {
            sink.lock()
                .unwrap()
                .push((request.operation(), outcome.is_ok()));
        },
    ));
    client
        .add_pr_comment(&AddPrComment {
            pull_request_id: "PR_kwDOsynth0001".into(),
            body: "Looks good".into(),
        })
        .unwrap();
    assert_eq!(*seen.lock().unwrap(), vec![(OperationId::W8, true)]);
    assert_eq!(
        stub.requests()[0].header("authorization"),
        Some(format!("Bearer {TOKEN}").as_str())
    );
}

#[test]
fn bad_credentials_are_not_authenticated() {
    let stub = Stub::serving(&["err_bad_credentials.http"]);
    assert!(matches!(
        stub.client().viewer().unwrap_err(),
        Error::NotAuthenticated { .. }
    ));
}

#[test]
fn forbidden_names_the_accepted_permission() {
    let stub = Stub::serving(&["err_forbidden_permission.http"]);
    assert_eq!(
        stub.client().viewer().unwrap_err(),
        Error::Forbidden {
            message: "Resource not accessible by personal access token".into(),
            accepted_permissions: Some("pull_requests=read".into()),
        }
    );
}

#[test]
fn graphql_forbidden_is_forbidden() {
    let stub = Stub::serving(&["err_graphql_forbidden.http"]);
    assert!(matches!(
        stub.client().repository(&repo()),
        Err(Error::Forbidden { .. })
    ));
}

#[test]
fn rate_limits_carry_their_reset_and_retry_after() {
    let stub = Stub::serving(&[
        "err_graphql_rate_limited.http",
        "err_secondary_rate_limit.http",
    ]);
    let client = stub.client();
    let primary = client.viewer().unwrap_err();
    assert!(
        matches!(
            primary,
            Error::RateLimited {
                reset_at: Some(1_893_456_000),
                ..
            }
        ),
        "{primary:?}"
    );
    assert!(matches!(
        client.viewer().unwrap_err(),
        Error::RateLimited {
            retry_after_secs: Some(60),
            ..
        }
    ));
}

#[test]
fn server_errors_are_retryable_and_html_bodies_malformed() {
    let stub = Stub::serving(&["err_bad_gateway.http", "err_html_body.http"]);
    let client = stub.client();
    assert!(client.viewer().unwrap_err().is_retryable());
    assert!(matches!(
        client.viewer().unwrap_err(),
        Error::Malformed(_) | Error::Http { .. }
    ));
}

#[test]
fn refused_nested_fields_keep_partial_data_through_the_poll() {
    let stub = Stub::serving(&["r5_poll_partial.http"]);
    let polls = stub
        .client()
        .poll_pull_requests(&[pr(), repo().pr(102), repo().pr(999)])
        .unwrap();
    assert_eq!(polls.len(), 3);
}

#[test]
fn an_unreachable_host_is_offline() {
    // Bind and drop to get a port nothing listens on.
    let port = TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let client = Client::new(
        PatTransport::with_base_url(TOKEN, format!("http://127.0.0.1:{port}")).unwrap(),
    );
    let err = client.viewer().unwrap_err();
    assert!(err.is_offline(), "{err:?}");
    assert!(!err.to_string().contains(TOKEN));
}
