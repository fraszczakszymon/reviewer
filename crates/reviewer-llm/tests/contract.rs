//! Contract tests: synthesized Anthropic responses (shaped per the claude-api reference) replayed
//! through the real HTTP client against a stub server on 127.0.0.1. No network.

mod common;

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::thread;

use common::sample_input;
use reviewer_llm::{
    AnthropicClient, AnthropicProvider, Attention, FollowUpScope, LlmError, LlmProvider,
    RunOptions, parse_messages_response,
};
use serde_json::{Value, json};

struct Canned {
    status: u16,
    headers: Vec<(&'static str, &'static str)>,
    body: String,
}

/// A 200 answer. A message is streamed, as the API answers `stream: true` (see [`sse`]); anything
/// else (token counts) is plain JSON.
fn ok(body: Value) -> Canned {
    if body["type"] == "message" {
        return Canned {
            status: 200,
            headers: vec![("content-type", "text/event-stream")],
            body: sse(&body),
        };
    }
    Canned {
        status: 200,
        headers: vec![],
        body: body.to_string(),
    }
}

/// A message as the Messages API streams it: `message_start` (no content yet, input usage), each
/// content block started, its text or thinking in two deltas (a signature for thinking), stopped;
/// `message_delta` with the stop reason and the cumulative usage; `message_stop`. Pings between,
/// as the API sends them.
fn sse(message: &Value) -> String {
    let mut events = Vec::new();
    let mut start = message.clone();
    start["content"] = json!([]);
    start["stop_reason"] = Value::Null;
    start["usage"]["output_tokens"] = json!(1);
    events.push(json!({"type": "message_start", "message": start}));
    events.push(json!({"type": "ping"}));
    for (index, block) in message["content"].as_array().unwrap().iter().enumerate() {
        let kind = block["type"].as_str().unwrap();
        let (field, delta_type) = if kind == "thinking" {
            ("thinking", "thinking_delta")
        } else {
            ("text", "text_delta")
        };
        let mut empty = block.clone();
        empty[field] = json!("");
        events.push(json!({"type": "content_block_start", "index": index, "content_block": empty}));
        let text = block[field].as_str().unwrap_or_default();
        let half = text
            .char_indices()
            .nth(text.chars().count() / 2)
            .map_or(0, |(at, _)| at);
        for piece in [&text[..half], &text[half..]] {
            events.push(json!({
                "type": "content_block_delta",
                "index": index,
                "delta": {"type": delta_type, field: piece}
            }));
        }
        if kind == "thinking" {
            events.push(json!({
                "type": "content_block_delta",
                "index": index,
                "delta": {"type": "signature_delta", "signature": "sig"}
            }));
        }
        events.push(json!({"type": "content_block_stop", "index": index}));
    }
    events.push(json!({
        "type": "message_delta",
        "delta": {"stop_reason": message["stop_reason"], "stop_sequence": null},
        "usage": message["usage"]
    }));
    events.push(json!({"type": "message_stop"}));
    events
        .iter()
        .map(|event| {
            format!(
                "event: {}\ndata: {event}\n\n",
                event["type"].as_str().unwrap()
            )
        })
        .collect()
}

#[derive(Debug, Clone)]
struct Captured {
    path: String,
    headers: Vec<(String, String)>,
    body: Value,
}

/// Serves the canned responses in order, one connection each; returns the base URL and the
/// captured requests.
fn stub(responses: Vec<Canned>) -> (String, Arc<Mutex<Vec<Captured>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let captured = Arc::new(Mutex::new(Vec::new()));
    let cap = captured.clone();
    thread::spawn(move || {
        for canned in responses {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut buf = Vec::new();
            let mut chunk = [0u8; 8192];
            let (head_end, content_len) = loop {
                let n = stream.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    break (buf.len(), 0);
                }
                buf.extend_from_slice(&chunk[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&buf[..pos]).to_lowercase();
                    let len = head
                        .lines()
                        .find_map(|l| l.strip_prefix("content-length:"))
                        .and_then(|v| v.trim().parse::<usize>().ok())
                        .unwrap_or(0);
                    break (pos + 4, len);
                }
            };
            while buf.len() < head_end + content_len {
                let n = stream.read(&mut chunk).unwrap_or(0);
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            let head = String::from_utf8_lossy(&buf[..head_end.saturating_sub(4)]).to_string();
            let mut lines = head.lines();
            let path = lines
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .unwrap_or("")
                .to_string();
            let headers = lines
                .filter_map(|l| l.split_once(':'))
                .map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string()))
                .collect();
            let body = serde_json::from_slice(&buf[head_end..]).unwrap_or(Value::Null);
            cap.lock().unwrap().push(Captured {
                path,
                headers,
                body,
            });

            let content_type = canned
                .headers
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("content-type"));
            let mut resp = format!(
                "HTTP/1.1 {} X\r\n{}connection: close\r\ncontent-length: {}\r\n",
                canned.status,
                if content_type {
                    ""
                } else {
                    "content-type: application/json\r\n"
                },
                canned.body.len()
            );
            for (k, v) in canned.headers {
                resp.push_str(&format!("{k}: {v}\r\n"));
            }
            resp.push_str("\r\n");
            resp.push_str(&canned.body);
            let _ = stream.write_all(resp.as_bytes());
        }
    });
    (url, captured)
}

fn provider(url: &str) -> AnthropicProvider {
    AnthropicProvider::from_client(AnthropicClient::with_base_url("sk-ant-test-KEY", url).unwrap())
}

fn message(text: &str, stop_reason: &str, usage: Value) -> Value {
    json!({
        "id": "msg_01ABC",
        "type": "message",
        "role": "assistant",
        "model": "claude-opus-5-5",
        "content": [
            {"type": "thinking", "thinking": "", "signature": "sig"},
            {"type": "text", "text": text}
        ],
        "stop_reason": stop_reason,
        "stop_sequence": null,
        "usage": usage
    })
}

fn ordering_text() -> String {
    json!({
        "summary": "Adds the widget model and endpoint.",
        "layers": [
            {"title": "Model", "narrative": "The data.", "node_ids": ["n_model"], "transition": "Now the API."},
            {"title": "API", "narrative": "The surface.", "node_ids": ["n_api", "n_util"], "transition": ""}
        ],
        "nodes": [
            {"node_id": "n_api", "explanation": "New endpoint.", "attention": "look_closely", "attention_reason": "No auth check"}
        ]
    })
    .to_string()
}

#[test]
fn ordering_run_parses_structured_output_usage_by_ttl_and_cache_reads() {
    let usage = json!({
        "input_tokens": 120,
        "cache_creation_input_tokens": 9000,
        "cache_read_input_tokens": 3000,
        "cache_creation": {"ephemeral_5m_input_tokens": 6000, "ephemeral_1h_input_tokens": 3000},
        "output_tokens": 2500,
        "service_tier": "standard"
    });
    let (url, captured) = stub(vec![ok(message(&ordering_text(), "end_turn", usage))]);
    let run = provider(&url)
        .run_ordering(&sample_input(), &RunOptions::default())
        .unwrap();

    // Request on the wire.
    let cap = captured.lock().unwrap()[0].clone();
    assert_eq!(cap.path, "/v1/messages");
    let h = |k: &str| {
        cap.headers
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
    };
    assert_eq!(h("x-api-key"), Some("sk-ant-test-KEY"));
    assert_eq!(h("anthropic-version"), Some("2026-10-21"));
    assert_eq!(cap.body["model"], "claude-opus-5-5");
    assert_eq!(cap.body["output_config"]["format"]["type"], "json_schema");
    assert!(!cap.body.to_string().contains("LOCKFILE-SECRET"));

    // Parsed output: thinking block skipped, JSON read from the text block, unplaced fallback.
    let o = &run.ordering;
    assert_eq!(o.summary, "Adds the widget model and endpoint.");
    assert_eq!(o.layers.len(), 3);
    assert_eq!(o.layers[2].nodes[0].node_id, "n_test");
    assert_eq!(
        o.layers[1].nodes[0].attention,
        Attention::LookClosely("No auth check".into())
    );

    // Usage split exactly.
    let u = run.meta.usage;
    assert_eq!(u.input_tokens, 120);
    assert_eq!(u.cache_write_5m_tokens, 6000);
    assert_eq!(u.cache_write_1h_tokens, 3000);
    assert_eq!(u.cache_read_tokens, 3000);
    assert_eq!(u.output_tokens, 2500);
    let want = (120.0 * 4.0 + 6000.0 * 5.0 + 3000.0 * 8.0 + 3000.0 * 0.2 + 2500.0 * 20.0) / 1e6;
    assert!((run.meta.cost.total - want).abs() < 1e-12);
    assert_eq!(run.meta.request_id.as_deref(), Some("msg_01ABC"));
}

#[test]
fn cache_creation_without_ttl_breakdown_counts_as_five_minute_writes() {
    let body = message(
        "ok",
        "end_turn",
        json!({"input_tokens": 1, "output_tokens": 2, "cache_creation_input_tokens": 700, "cache_read_input_tokens": null}),
    );
    let r = parse_messages_response(200, None, &body.to_string()).unwrap();
    assert_eq!(r.usage.cache_write_5m_tokens, 700);
    assert_eq!(r.usage.cache_write_1h_tokens, 0);
    assert_eq!(r.usage.cache_read_tokens, 0);
}

#[test]
fn partial_ttl_breakdown_puts_the_remainder_in_five_minute() {
    let body = message(
        "ok",
        "end_turn",
        json!({"input_tokens": 1, "output_tokens": 2, "cache_creation_input_tokens": 1000,
               "cache_creation": {"ephemeral_5m_input_tokens": 100, "ephemeral_1h_input_tokens": 400}}),
    );
    let r = parse_messages_response(200, None, &body.to_string()).unwrap();
    assert_eq!(r.usage.cache_write_5m_tokens, 600);
    assert_eq!(r.usage.cache_write_1h_tokens, 400);
}

#[test]
fn refusal_is_a_typed_error_with_billed_usage() {
    let body = message(
        "",
        "refusal",
        json!({"input_tokens": 50, "output_tokens": 3, "cache_read_input_tokens": 10}),
    );
    let err = parse_messages_response(200, None, &body.to_string()).unwrap_err();
    assert!(matches!(err, LlmError::Refusal { .. }));
    let u = err.billed_usage().unwrap();
    assert_eq!(
        (u.input_tokens, u.cache_read_tokens, u.output_tokens),
        (50, 10, 3)
    );
}

#[test]
fn max_tokens_truncation_is_a_typed_error_through_the_provider() {
    let body = message(
        "{\"summary\": \"cut of",
        "max_tokens",
        json!({"input_tokens": 10, "output_tokens": 16000}),
    );
    let (url, _) = stub(vec![ok(body)]);
    let err = provider(&url)
        .run_ordering(&sample_input(), &RunOptions::default())
        .unwrap_err();
    assert!(matches!(err, LlmError::MaxTokens { .. }));
    assert_eq!(err.billed_usage().unwrap().output_tokens, 16000);
}

/// Structured outputs write an object's fields in the schema's `properties` order, so the schema
/// must go out in reading order: the summary first, a layer's title before its narrative and
/// nodes, a note's node before what it says. (Sent with its keys sorted, it had the model write
/// the summary last and a layer's narrative before naming it; it answered with empty skeletons.)
#[test]
fn the_schema_goes_out_in_writing_order() {
    let usage = json!({"input_tokens": 10, "output_tokens": 100});
    let (url, captured) = stub(vec![ok(message(&ordering_text(), "end_turn", usage))]);
    provider(&url)
        .run_ordering(&sample_input(), &RunOptions::default())
        .unwrap();
    let body = captured.lock().unwrap()[0].body.clone();
    let schema = &body["output_config"]["format"]["schema"];
    let keys = |v: &Value| {
        let properties = v["properties"].as_object().unwrap();
        properties.keys().cloned().collect::<Vec<_>>()
    };
    assert_eq!(keys(schema), ["summary", "layers", "nodes"]);
    assert_eq!(
        keys(&schema["properties"]["layers"]["items"]),
        ["title", "narrative", "node_ids", "transition"]
    );
    assert_eq!(
        keys(&schema["properties"]["nodes"]["items"]),
        ["node_id", "explanation", "attention", "attention_reason"]
    );
}

#[test]
fn an_empty_answer_is_an_error_quoting_the_reasoning_summary() {
    // Schema-valid but empty, as the model answered while the schema went out with its keys
    // sorted (and so the summary last).
    let skeleton = r#"{"layers":[{"narrative":"","node_ids":[],"title":"","transition":""}],"nodes":[],"summary":""}"#;
    let mut body = message(
        skeleton,
        "end_turn",
        json!({"input_tokens": 25, "cache_creation_input_tokens": 7765, "output_tokens": 922}),
    );
    body["content"][0]["thinking"] = json!("The diffs   look\nincomplete, so I return nothing.");
    let (url, captured) = stub(vec![ok(body)]);
    let err = provider(&url)
        .run_ordering(&sample_input(), &RunOptions::default())
        .unwrap_err();
    let LlmError::EmptyAnswer {
        stop_reason,
        reasoning,
        usage,
    } = &err
    else {
        panic!("{err:?}");
    };
    assert_eq!(stop_reason.as_deref(), Some("end_turn"));
    assert_eq!(
        reasoning.as_deref(),
        Some("The diffs look incomplete, so I return nothing.")
    );
    assert_eq!(usage.output_tokens, 922);
    assert_eq!(err.billed_usage().unwrap().cache_write_5m_tokens, 7765);
    // The summary is asked for on the wire.
    let cap = captured.lock().unwrap()[0].clone();
    assert_eq!(cap.body["thinking"]["display"], "summarized");
}

#[test]
fn invalid_structured_output_keeps_usage() {
    let body = message(
        "Sure! Here is the ordering",
        "end_turn",
        json!({"input_tokens": 10, "output_tokens": 20}),
    );
    let (url, _) = stub(vec![ok(body)]);
    let err = provider(&url)
        .run_ordering(&sample_input(), &RunOptions::default())
        .unwrap_err();
    assert!(matches!(err, LlmError::InvalidOutput { .. }));
    assert_eq!(err.billed_usage().unwrap().output_tokens, 20);
}

fn error_body(kind: &str, msg: &str) -> String {
    json!({"type": "error", "error": {"type": kind, "message": msg}, "request_id": "req_011X"})
        .to_string()
}

fn run_err(canned: Canned) -> LlmError {
    let (url, _) = stub(vec![canned]);
    provider(&url)
        .run_ordering(&sample_input(), &RunOptions::default())
        .unwrap_err()
}

#[test]
fn error_bodies_map_to_typed_errors() {
    let e = run_err(Canned {
        status: 401,
        headers: vec![],
        body: error_body("authentication_error", "invalid x-api-key"),
    });
    assert!(matches!(e, LlmError::InvalidApiKey));
    assert!(!e.to_string().contains("sk-ant"));

    let e = run_err(Canned {
        status: 429,
        headers: vec![("retry-after", "42")],
        body: error_body("rate_limit_error", "slow down"),
    });
    assert!(matches!(
        e,
        LlmError::RateLimited {
            retry_after_secs: Some(42)
        }
    ));

    let e = run_err(Canned {
        status: 529,
        headers: vec![],
        body: error_body("overloaded_error", "Overloaded"),
    });
    assert!(matches!(
        e,
        LlmError::Overloaded {
            retry_after_secs: None
        }
    ));

    let e = run_err(Canned {
        status: 400,
        headers: vec![],
        body: error_body("invalid_request_error", "messages: roles must alternate"),
    });
    match e {
        LlmError::Api {
            status,
            error_type,
            message,
            request_id,
        } => {
            assert_eq!(status, 400);
            assert_eq!(error_type, "invalid_request_error");
            assert!(message.contains("alternate"));
            assert_eq!(request_id.as_deref(), Some("req_011X"));
        }
        other => panic!("unexpected {other:?}"),
    }

    // A non-JSON gateway error still yields a typed error.
    let e = run_err(Canned {
        status: 502,
        headers: vec![],
        body: "<html>bad gateway</html>".into(),
    });
    assert!(matches!(e, LlmError::Api { status: 502, .. }));
}

#[test]
fn network_failure_is_typed_and_leaks_no_key() {
    // Nothing listens on this port.
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    drop(l);
    let e = provider(&url)
        .run_ordering(&sample_input(), &RunOptions::default())
        .unwrap_err();
    assert!(matches!(e, LlmError::Network(_)));
    assert!(!e.to_string().contains("sk-ant"));
}

#[test]
fn client_debug_redacts_the_key() {
    let c = AnthropicClient::new("sk-ant-secret").unwrap();
    assert!(!format!("{c:?}").contains("sk-ant-secret"));
}

#[test]
fn count_tokens_endpoint_feeds_the_estimate() {
    let (url, captured) = stub(vec![ok(json!({"input_tokens": 12_345}))]);
    let est = provider(&url)
        .estimate_ordering(&sample_input(), &RunOptions::default())
        .unwrap();
    assert_eq!(est.input_tokens, 12_345);
    // Opus: 12,345 tokens as 5-minute cache writes + assumed output.
    let want_in = 12_345.0 * 5.0 / 1e6;
    assert!((est.cost.cache_write_5m - want_in).abs() < 1e-12);
    assert!(est.cost.output > 0.0);

    let cap = captured.lock().unwrap()[0].clone();
    assert_eq!(cap.path, "/v1/messages/count_tokens");
    assert_eq!(cap.body["model"], "claude-opus-5-5");
    assert!(cap.body.get("max_tokens").is_none());
    assert!(cap.body.get("output_config").is_none());
}

#[test]
fn count_tokens_error_is_typed() {
    let (url, _) = stub(vec![Canned {
        status: 401,
        headers: vec![],
        body: error_body("authentication_error", "bad key"),
    }]);
    let e = provider(&url)
        .estimate_ordering(&sample_input(), &RunOptions::default())
        .unwrap_err();
    assert!(matches!(e, LlmError::InvalidApiKey));
}

#[test]
fn followup_over_http_sends_the_same_cached_prefix_and_reports_cache_reads() {
    let first = ok(message(
        &ordering_text(),
        "end_turn",
        json!({"input_tokens": 100, "output_tokens": 900, "cache_creation_input_tokens": 8000,
               "cache_creation": {"ephemeral_5m_input_tokens": 8000, "ephemeral_1h_input_tokens": 0},
               "cache_read_input_tokens": 0}),
    ));
    let second = ok(message(
        "It adds the model.",
        "end_turn",
        json!({"input_tokens": 60, "output_tokens": 120, "cache_creation_input_tokens": 900,
               "cache_read_input_tokens": 8000}),
    ));
    let (url, captured) = stub(vec![first, second]);
    let p = provider(&url);
    let run = p
        .run_ordering(&sample_input(), &RunOptions::default())
        .unwrap();
    let ans = p
        .ask_followup(&run.session, &FollowUpScope::Pr, "What changed?", None)
        .unwrap();
    assert_eq!(ans.text, "It adds the model.");
    assert_eq!(ans.meta.usage.cache_read_tokens, 8000);
    assert_eq!(ans.meta.usage.cache_write_5m_tokens, 900);

    let caps = captured.lock().unwrap();
    let prefix = |c: &Captured| {
        serde_json::to_vec(&json!([
            c.body["model"],
            c.body["system"],
            c.body["messages"][0]["content"][0]
        ]))
        .unwrap()
    };
    assert_eq!(prefix(&caps[0]), prefix(&caps[1]));
}

/// Messages go out with `stream: true` and room for a large PR's answer.
#[test]
fn messages_are_streamed() {
    let usage = json!({"input_tokens": 10, "output_tokens": 100});
    let (url, captured) = stub(vec![ok(message(&ordering_text(), "end_turn", usage))]);
    let run = provider(&url)
        .run_ordering(&sample_input(), &RunOptions::default())
        .unwrap();
    assert_eq!(run.ordering.summary, "Adds the widget model and endpoint.");
    let body = captured.lock().unwrap()[0].body.clone();
    assert_eq!(body["stream"], true);
    assert_eq!(body["max_tokens"], 64000);
}

#[test]
fn a_stream_that_stops_early_is_a_network_failure() {
    let usage = json!({"input_tokens": 10, "output_tokens": 100});
    let full = sse(&message(&ordering_text(), "end_turn", usage));
    let cut = full[..full.find("event: message_delta").unwrap()].to_owned();
    let e = run_err(Canned {
        status: 200,
        headers: vec![("content-type", "text/event-stream")],
        body: cut,
    });
    assert!(
        matches!(e, LlmError::Network(ref m) if m.contains("closed")),
        "{e:?}"
    );
}

#[test]
fn an_error_event_mid_stream_is_that_error() {
    let usage = json!({"input_tokens": 10, "output_tokens": 100});
    let full = sse(&message(&ordering_text(), "end_turn", usage));
    let mut body = full[..full.find("event: content_block_stop").unwrap()].to_owned();
    body.push_str(
        "event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\",\"message\":\"Overloaded\"}}\n\n",
    );
    let e = run_err(Canned {
        status: 200,
        headers: vec![("content-type", "text/event-stream")],
        body,
    });
    assert!(matches!(e, LlmError::Overloaded { .. }), "{e:?}");
}

/// An answer that comes back as plain JSON after all (a proxy that doesn't stream) still reads.
#[test]
fn an_answer_that_isnt_streamed_still_reads() {
    let usage = json!({"input_tokens": 10, "output_tokens": 100});
    let (url, _) = stub(vec![Canned {
        status: 200,
        headers: vec![],
        body: message(&ordering_text(), "end_turn", usage).to_string(),
    }]);
    let run = provider(&url)
        .run_ordering(&sample_input(), &RunOptions::default())
        .unwrap();
    assert_eq!(run.ordering.summary, "Adds the widget model and endpoint.");
}
