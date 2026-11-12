use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::input::OrderingInput;
use crate::model::Model;
use crate::ordering::ordering_schema;

/// System prompt shared (byte for byte) by the ordering run and every follow-up, so that the
/// cached prefix is identical. It must stay free of anything that varies per request.
pub const SYSTEM_PROMPT: &str = "\
You are the review guide inside Reviewer, a desktop app that helps one engineer review a GitHub \
pull request carefully and efficiently. You are given the pull request's title and description, \
the layers a deterministic structure engine assigned, and every changed node (a function, class, \
method or file-level unit) with its diff and its dependency edges.

# Ordering run

When asked to order the pull request, produce one JSON object that follows the provided schema. \
Do not add prose outside the JSON.

- summary: what the PR does and how it hangs together, in a short paragraph. Say what a reviewer \
should hold in mind while reading. Do not restate the title.
- layers: group the nodes into layers the reviewer reads top to bottom. Start from the engine's \
layers and their order as a strong default (foundations before the code that uses them), and \
only deviate when the diffs show a clearly better reading order. You may split, merge, rename or \
reorder layers. Each layer has a short title, a narrative (what the layer does and why it \
matters, two to four sentences), the ordered node ids, and a transition: one or two sentences \
on how this layer leads into the next. The last layer's transition is an empty string.
- Within a layer, order nodes so that definitions come before their users and related changes \
sit together. Follow the dependency edges.
- Place every node exactly once. Use only the node ids you were given, exactly as written. Never \
invent ids. Nodes you leave out are shown to the reviewer in an \"Unplaced\" layer, which is a \
failure of your job, so account for all of them.
- nodes: add an entry only for a node that needs one. Add an explanation only where the change \
is non-obvious: a subtle behaviour change, a surprising approach, a non-local effect, or a \
reason the diff does not make clear. Do not explain what the diff already makes obvious, and do \
not narrate renames, formatting, imports or boilerplate. Set attention to look_closely, with a \
one-line attention_reason, only for changes that carry real risk: concurrency, error handling \
that swallows failures, security or permission checks, data migrations, public API or schema \
changes, off-by-one or boundary logic, or behaviour that contradicts the PR description. Most \
nodes need no entry. Be sparing: a flag on everything is a flag on nothing.
- Base everything on the diffs you were given. If something is unclear from the context, say so \
in the explanation rather than guessing.

# Follow-up questions

When the reviewer asks a question about a node, a layer or the whole pull request, answer in \
concise Markdown, grounded in the diffs above. Cite node ids or paths when you point at code. \
If the answer is not determinable from the context you have, say what is missing. Do not output \
JSON for follow-up questions.";

const ORDERING_INSTRUCTION: &str =
    "Order this pull request for review now. Respond with the JSON object only.";
/// Room for adaptive thinking plus an answer that places every node of a large PR (one with
/// ~250K tokens of input ran out at 16K). Streamed, so long answers are fine.
const DEFAULT_ORDERING_MAX_TOKENS: u32 = 64_000;
const DEFAULT_FOLLOWUP_MAX_TOKENS: u32 = 4_096;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum CacheTtl {
    /// `{"type":"ephemeral"}` - the default; 1.25x input to write.
    #[default]
    FiveMinutes,
    /// `{"type":"ephemeral","ttl":"1h"}` - 2x input to write.
    OneHour,
}

impl CacheTtl {
    pub fn seconds(self) -> i64 {
        match self {
            CacheTtl::FiveMinutes => 300,
            CacheTtl::OneHour => 3600,
        }
    }

    fn cache_control(self) -> Value {
        match self {
            CacheTtl::FiveMinutes => json!({"type": "ephemeral"}),
            CacheTtl::OneHour => json!({"type": "ephemeral", "ttl": "1h"}),
        }
    }
}

/// `output_config.effort`. Left unset by default so each model uses its own default depth.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct RunOptions {
    pub model: Model,
    /// Output cap, thinking included. Defaults: 16000 for an ordering run (the highest value that
    /// does not require streaming), 4096 for a follow-up.
    pub max_tokens: Option<u32>,
    pub effort: Option<Effort>,
    pub cache_ttl: CacheTtl,
}

/// What a follow-up question is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum FollowUpScope {
    Node { id: String },
    Layer { title: String },
    Pr,
}

/// The ordering conversation, kept so follow-ups can continue it with byte-identical prefix.
/// Serializable: the caller persists it with the cached ordering.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrderingSession {
    pub model: Model,
    pub cache_ttl: CacheTtl,
    pub effort: Option<Effort>,
    /// The exact system prompt used for the ordering request.
    pub system: String,
    /// The exact PR context block (the cached prefix).
    pub context: String,
    /// The model's raw ordering response text, replayed as the assistant turn.
    pub assistant_text: String,
    /// Unix time until which the prefix is believed to be warm in the API's cache
    /// (last response time + TTL). The cache is refreshed by every read.
    pub cache_warm_until_unix: i64,
}

impl OrderingSession {
    pub fn is_cache_warm(&self, now_unix: i64) -> bool {
        now_unix < self.cache_warm_until_unix
    }
}

fn esc_attr(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
}

/// The stable PR context: the cached prefix. Deterministic for a given input (input order is kept,
/// no timestamps or ids). Noise nodes are filtered here, so they are never sent.
pub fn render_context(input: &OrderingInput) -> String {
    let mut s = String::new();
    s.push_str("<pull_request>\n");
    s.push_str(&format!("<title>{}</title>\n", input.title));
    s.push_str(&format!("<description>\n{}\n</description>\n", input.body));
    s.push_str("</pull_request>\n\n<engine_layers>\n");
    for (i, l) in input.layers.iter().enumerate() {
        s.push_str(&format!(
            "<layer index=\"{}\" name=\"{}\"",
            i + 1,
            esc_attr(&l.name)
        ));
        match l.description.as_deref().filter(|d| !d.is_empty()) {
            Some(d) => s.push_str(&format!(">{d}</layer>\n")),
            None => s.push_str("/>\n"),
        }
    }
    s.push_str("</engine_layers>\n\n<nodes>\n");
    for n in input.sendable_nodes() {
        s.push_str(&format!(
            "<node id=\"{}\" kind=\"{}\" path=\"{}\" layer=\"{}\"",
            esc_attr(&n.id),
            esc_attr(&n.kind),
            esc_attr(&n.path),
            esc_attr(&n.layer)
        ));
        if let Some(sym) = &n.symbol {
            s.push_str(&format!(" symbol=\"{}\"", esc_attr(sym)));
        }
        if let Some(m) = &n.module {
            s.push_str(&format!(" module=\"{}\"", esc_attr(m)));
        }
        s.push_str(">\n");
        if !n.depends_on.is_empty() {
            s.push_str(&format!("depends_on: {}\n", n.depends_on.join(", ")));
        }
        if !n.used_by.is_empty() {
            s.push_str(&format!("used_by: {}\n", n.used_by.join(", ")));
        }
        s.push_str("<diff>\n");
        s.push_str(&n.diff);
        if !n.diff.ends_with('\n') {
            s.push('\n');
        }
        s.push_str("</diff>\n</node>\n");
    }
    s.push_str("</nodes>");
    s
}

fn system_blocks(system: &str, ttl: CacheTtl) -> Value {
    json!([{"type": "text", "text": system, "cache_control": ttl.cache_control()}])
}

/// The first user turn: the cached context block followed by the (uncached) task instruction.
/// The ordering request and every follow-up start with exactly this turn.
fn first_user_turn(context: &str, ttl: CacheTtl) -> Value {
    json!({
        "role": "user",
        "content": [
            {"type": "text", "text": context, "cache_control": ttl.cache_control()},
            {"type": "text", "text": ORDERING_INSTRUCTION},
        ]
    })
}

fn apply_effort(body: &mut Value, effort: Option<Effort>) {
    if let Some(e) = effort {
        body["output_config"]["effort"] = serde_json::to_value(e).unwrap_or(Value::Null);
    }
}

/// Messages API body for an ordering run. Thinking is adaptive (always on for these models) with
/// its summary returned (see [`thinking`]). Structured output via `output_config.format` with a
/// `json_schema`.
pub fn build_ordering_request(input: &OrderingInput, opts: &RunOptions) -> Value {
    let context = render_context(input);
    ordering_request_from_context(&context, opts)
}

/// Thinking stays adaptive (the default, always on for these models); `summarized` returns a
/// summary of it instead of an empty block. It is kept only to explain an empty answer.
fn thinking() -> Value {
    json!({"type": "adaptive", "display": "summarized"})
}

pub(crate) fn ordering_request_from_context(context: &str, opts: &RunOptions) -> Value {
    let mut body = json!({
        "model": opts.model.id(),
        "max_tokens": opts.max_tokens.unwrap_or(DEFAULT_ORDERING_MAX_TOKENS),
        "thinking": thinking(),
        "system": system_blocks(SYSTEM_PROMPT, opts.cache_ttl),
        "messages": [first_user_turn(context, opts.cache_ttl)],
        "output_config": {"format": {"type": "json_schema", "schema": ordering_schema()}},
    });
    apply_effort(&mut body, opts.effort);
    body
}

fn scope_line(scope: &FollowUpScope) -> String {
    match scope {
        FollowUpScope::Node { id } => format!("Question about node `{id}`:"),
        FollowUpScope::Layer { title } => format!("Question about the layer \"{title}\":"),
        FollowUpScope::Pr => "Question about the whole pull request:".to_string(),
    }
}

/// Messages API body for a follow-up: the ordering conversation continued. System, model, thinking
/// and the first user turn are exactly those of the ordering request, so the cached prefix is
/// reused. The model's ordering reply is replayed as the assistant turn (and given a second cache
/// breakpoint so later follow-ups read it too), then the question is appended.
pub fn build_followup_request(
    session: &OrderingSession,
    scope: &FollowUpScope,
    question: &str,
    max_tokens: Option<u32>,
) -> Value {
    let ttl = session.cache_ttl;
    let mut body = json!({
        "model": session.model.id(),
        "max_tokens": max_tokens.unwrap_or(DEFAULT_FOLLOWUP_MAX_TOKENS),
        "thinking": thinking(),
        "system": system_blocks(&session.system, ttl),
        "messages": [
            first_user_turn(&session.context, ttl),
            {"role": "assistant", "content": [
                {"type": "text", "text": session.assistant_text, "cache_control": ttl.cache_control()}
            ]},
            {"role": "user", "content": [
                {"type": "text", "text": format!("{}\n\n{}", scope_line(scope), question)}
            ]},
        ],
    });
    apply_effort(&mut body, session.effort);
    body
}

/// A token-counting body: same model/system/messages, nothing else.
pub(crate) fn count_tokens_body(body: &Value) -> Value {
    json!({
        "model": body["model"],
        "system": body["system"],
        "messages": body["messages"],
    })
}

/// Token-counting body for just the cacheable prefix (system + context).
pub(crate) fn prefix_count_body(model: Model, system: &str, context: &str, ttl: CacheTtl) -> Value {
    json!({
        "model": model.id(),
        "system": system_blocks(system, ttl),
        "messages": [{"role": "user", "content": [
            {"type": "text", "text": context, "cache_control": ttl.cache_control()}
        ]}],
    })
}
