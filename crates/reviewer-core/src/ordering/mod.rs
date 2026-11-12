//! Ordering runs (spec: user stories 109–125; Implementation Decisions › LLM orchestrator, Cost
//! ledger; tickets 26–29): one manually triggered LLM call that returns the PR's summary, its
//! layers with narratives and transition notes, the reading order of every node, explanations of
//! non-obvious changes and look-closely flags. Follow-up questions continue its conversation.
//!
//! - **Nothing runs on its own.** Only [`Core::run_ordering`] and [`Core::ask_followup`] spend
//!   money; [`Core::estimate_ordering`] and [`Core::estimate_followup`] use the free
//!   token-counting endpoint (online). Everything else reads what is stored and works offline.
//! - **Input** ([`Core::ordering_input`]): the pinned revision's structure read dependencies
//!   first, each node with the diff of its display hunks, its layer, module and dependency edges.
//!   Noise files are never sent.
//! - **Validation** is the LLM crate's: unknown node ids are rejected and nodes the model left
//!   out go to an "Unplaced" layer.
//! - **Cache.** Results are stored per revision (head and merge base) with the block identities
//!   of every node sent, and the conversation (`OrderingSession`) follow-ups continue. Reopening a
//!   PR shows the stored result; regenerating replaces it.
//! - **Stale orderings** (ticket 28): on a revision without its own ordering, the most recent one
//!   is shown marked stale, its nodes carried over by block identity (see `carry`).
//! - **Cost ledger.** Every call is recorded with [`Core::record_usage`], including failures
//!   that were billed (a refusal, a cut-off or invalid output).
//! - **Explanations** can be dismissed (persisted per ordering and node); follow-up answers are
//!   stored with the ordering, attached to the node, layer or PR they were asked about.

mod carry;
mod input;
mod store;

use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use reviewer_git as git;
use reviewer_llm::{
    CallMeta, FollowUpScope, LlmError, OrderingInput, Purpose, RunOptions, UsageContext,
    UsageRecord,
};
use serde::{Deserialize, Serialize};

use crate::Core;
use crate::error::{CoreError, Result};
use crate::follow::FollowedPr;
use crate::llm::SharedLlm;
use crate::registry::RepositoryId;
use crate::structure::{PrStructure, ReadingDirection};

use input::CurrentNode;

/// An ordering as the Layers view shows it on the pinned revision.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PrOrdering {
    pub id: i64,
    /// The revision it was generated for.
    pub generated_for: OrderingRevision,
    /// Generated for another revision (or for other changes, after noise settings changed): its
    /// nodes were carried over by block identity, and changed or new ones are in Unplaced.
    pub stale: bool,
    pub summary: String,
    /// In reading order: the model's layers, then Unplaced (if any), then noise files (if any).
    /// Every node of the pinned revision's structure is in exactly one layer.
    pub layers: Vec<OrderingLayer>,
    /// Nodes in Unplaced because they changed or are new since the ordering was generated.
    pub changed_nodes: u32,
    /// Node ids the model returned that aren't in the PR (rejected).
    pub unknown_ids: Vec<String>,
    /// Nodes the model left out (in Unplaced).
    pub unplaced_by_model: Vec<String>,
    /// The run: model, tokens, duration and cost.
    pub run: LlmCall,
    /// Follow-up questions and answers, oldest first.
    pub followups: Vec<FollowUp>,
    /// Until when (unix seconds) the conversation is believed to be in the API's cache. Later
    /// follow-ups write it again, which costs more (see [`Core::estimate_followup`]).
    pub cache_warm_until_unix: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderingRevision {
    pub head_oid: String,
    pub merge_base_oid: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum OrderingLayerKind {
    /// A layer the model formed.
    Placed,
    /// Nodes the model left out, and (stale orderings) nodes that changed or are new.
    Unplaced,
    /// Noise files: never sent, never ordered.
    Noise,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderingLayer {
    pub title: String,
    pub narrative: String,
    /// How it leads into the next layer; `None` on the last placed layer, Unplaced and noise.
    pub transition: Option<String>,
    pub kind: OrderingLayerKind,
    /// Node ids (of the pinned revision's structure) in reading order, with their notes.
    pub nodes: Vec<OrderingNode>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderingNode {
    pub node_id: String,
    /// Only where the model judged the change non-obvious.
    pub explanation: Option<String>,
    /// The reviewer dismissed the explanation.
    pub explanation_dismissed: bool,
    /// "Look closely", with the one-line reason.
    pub look_closely: Option<String>,
    /// Changed or new since the ordering was generated (it's in Unplaced).
    pub changed: bool,
}

/// What a follow-up question is about.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum FollowUpTarget {
    Node {
        id: String,
    },
    /// A layer of the ordering, by its title.
    Layer {
        title: String,
    },
    /// The whole PR (the summary).
    Pr,
}

impl FollowUpTarget {
    fn scope(&self) -> FollowUpScope {
        match self {
            FollowUpTarget::Node { id } => FollowUpScope::Node { id: id.clone() },
            FollowUpTarget::Layer { title } => FollowUpScope::Layer {
                title: title.clone(),
            },
            FollowUpTarget::Pr => FollowUpScope::Pr,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FollowUp {
    pub id: i64,
    pub target: FollowUpTarget,
    pub question: String,
    /// Markdown.
    pub answer: String,
    pub call: LlmCall,
}

/// One LLM call's model, tokens, duration and cost (the cost badge).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LlmCall {
    pub model: String,
    pub created_unix: i64,
    pub duration_ms: u64,
    pub input_tokens: u64,
    pub cache_read_tokens: u64,
    pub cache_write_5m_tokens: u64,
    pub cache_write_1h_tokens: u64,
    pub output_tokens: u64,
    /// Dollars, as computed when the call finished.
    pub cost: f64,
    pub pricing_date: String,
}

impl From<&CallMeta> for LlmCall {
    fn from(meta: &CallMeta) -> Self {
        LlmCall {
            model: meta.model.clone(),
            created_unix: meta.created_unix,
            duration_ms: meta.duration_ms,
            input_tokens: meta.usage.input_tokens,
            cache_read_tokens: meta.usage.cache_read_tokens,
            cache_write_5m_tokens: meta.usage.cache_write_5m_tokens,
            cache_write_1h_tokens: meta.usage.cache_write_1h_tokens,
            output_tokens: meta.usage.output_tokens,
            cost: meta.cost.total,
            pricing_date: meta.cost.pricing_as_of.clone(),
        }
    }
}

/// What an ordering run would cost, before it runs.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderingCostEstimate {
    pub model: String,
    /// Prompt tokens, from the token-counting endpoint.
    pub input_tokens: u64,
    /// Output (thinking included) the estimate assumes.
    pub assumed_output_tokens: u64,
    /// Dollars: the prompt priced as a cache write, plus the assumed output.
    pub cost: f64,
    pub pricing_date: String,
    /// Nodes sent, and noise files left out.
    pub nodes: u32,
    pub noise_files: u32,
}

/// What a follow-up would cost, before it is sent.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FollowUpCostEstimate {
    pub model: String,
    /// The cached prefix (system prompt and PR context).
    pub prefix_tokens: u64,
    pub total_input_tokens: u64,
    /// False when the cached prefix has probably expired: it is written again (higher cost).
    pub cache_warm: bool,
    pub assumed_output_tokens: u64,
    pub cost: f64,
    pub pricing_date: String,
}

/// PRs with an ordering run in flight, so a double click can't pay twice.
#[derive(Default)]
pub(crate) struct RunGuard {
    running: Mutex<HashSet<(RepositoryId, u64)>>,
}

struct RunTicket<'a> {
    guard: &'a RunGuard,
    key: (RepositoryId, u64),
}

impl RunGuard {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashSet<(RepositoryId, u64)>> {
        self.running
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn start(&self, repository_id: RepositoryId, number: u64) -> Result<RunTicket<'_>> {
        let key = (repository_id, number);
        if !self.lock().insert(key) {
            return Err(CoreError::Ordering {
                message: "An ordering run for this PR is already in progress.".into(),
            });
        }
        Ok(RunTicket { guard: self, key })
    }
}

impl Drop for RunTicket<'_> {
    fn drop(&mut self) {
        self.guard.lock().remove(&self.key);
    }
}

/// The pinned revision, laid out for orderings.
struct Prepared {
    followed: FollowedPr,
    revision: git::Revision,
    built: PrStructure,
    diff: Arc<git::Diff>,
    nodes: Vec<CurrentNode>,
}

impl Prepared {
    fn input(&self) -> OrderingInput {
        input::build(
            &self.followed.title,
            &self.followed.body,
            &self.built,
            &self.diff,
        )
    }

    fn is_current(&self, stored: &store::StoredOrdering) -> bool {
        stored.head_oid == self.revision.head.as_str()
            && stored.merge_base_oid == self.revision.merge_base.as_str()
            && stored.fingerprint == input::fingerprint(self.nodes.iter())
    }
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn short(oid: &str) -> &str {
    &oid[..oid.len().min(7)]
}

impl Core {
    /// What an ordering run of the pinned revision sends: the PR's title and description, the
    /// layers, and every node with its diff and edges, read dependencies first. Noise files are
    /// left out (their paths are listed in `noise_paths`). Works offline; calls no LLM.
    pub fn ordering_input(
        &self,
        repository_id: RepositoryId,
        number: u64,
    ) -> Result<OrderingInput> {
        Ok(self.prepare(repository_id, number)?.input())
    }

    /// The token count (from the token-counting endpoint, so online) and estimated cost of an
    /// ordering run of the pinned revision. Free: nothing is generated or recorded.
    pub fn estimate_ordering(
        &self,
        repository_id: RepositoryId,
        number: u64,
    ) -> Result<OrderingCostEstimate> {
        let provider = self.require_llm()?;
        let prepared = self.prepare(repository_id, number)?;
        let input = sendable_input(&prepared)?;
        let opts = self.run_options()?;
        let estimate = provider
            .estimate_ordering(&input, &opts)
            .map_err(llm_failure)?;
        Ok(OrderingCostEstimate {
            model: estimate.model.id().to_string(),
            input_tokens: estimate.input_tokens,
            assumed_output_tokens: estimate.assumed_output_tokens,
            cost: estimate.cost.total,
            pricing_date: estimate.cost.pricing_as_of,
            nodes: input.sendable_nodes().len() as u32,
            noise_files: input.noise_paths.len() as u32,
        })
    }

    /// Runs one ordering run of the pinned revision (manual only: this spends money), stores the
    /// result for that revision, replacing an earlier one, and records the usage. A failure the
    /// API still billed (refusal, cut-off, invalid output) is recorded too.
    pub fn run_ordering(&self, repository_id: RepositoryId, number: u64) -> Result<PrOrdering> {
        let provider = self.require_llm()?;
        let _running = self.ordering_runs.start(repository_id, number)?;
        let prepared = self.prepare(repository_id, number)?;
        let input = sendable_input(&prepared)?;
        let opts = self.run_options()?;
        let repository = self.repository(repository_id)?;
        let context = UsageContext {
            pr: format!("{}#{number}", repository.full_name),
            revision: prepared.revision.head.to_string(),
        };

        let started = Instant::now();
        let run = match provider.run_ordering(&input, &opts) {
            Ok(run) => run,
            Err(error) => {
                self.record_billed_failure(
                    &provider,
                    &repository.full_name,
                    number,
                    opts.model.id(),
                    Purpose::Ordering,
                    &context,
                    started,
                    &error,
                );
                return Err(llm_failure(error));
            }
        };
        // The money is spent: record it before anything else can fail.
        self.record_usage(
            &repository.full_name,
            number,
            &run.meta.usage_record(Purpose::Ordering, &context),
        )?;

        let node_blocks = input::node_blocks(&prepared.nodes);
        let fingerprint = input::fingerprint(prepared.nodes.iter());
        let head = prepared.revision.head.to_string();
        let merge_base = prepared.revision.merge_base.to_string();
        let id = self.store.with(|conn| {
            store::insert(
                conn,
                repository_id,
                number,
                &store::NewOrdering {
                    head_oid: &head,
                    merge_base_oid: &merge_base,
                    fingerprint: &fingerprint,
                    ordering: &run.ordering,
                    report: &run.report,
                    node_blocks: &node_blocks,
                    session: &run.session,
                    meta: &run.meta,
                },
            )
        })?;
        let stored = self
            .store
            .with(|conn| store::find_by_id(conn, repository_id, number, id))?
            .ok_or_else(|| CoreError::Ordering {
                message: "The ordering was generated but couldn't be saved.".into(),
            })?;
        self.ordering_view(&prepared, stored)
    }

    /// The ordering to show on the pinned revision, from this machine (no LLM call): the one
    /// generated for it, else the most recent one of the PR marked stale, with its nodes carried
    /// over by block identity. `None` when the PR has none.
    pub fn ordering(&self, repository_id: RepositoryId, number: u64) -> Result<Option<PrOrdering>> {
        let revision = self.pinned_revision(repository_id, number)?;
        let stored = self.store.with(|conn| {
            store::find(
                conn,
                repository_id,
                number,
                revision.head.as_str(),
                revision.merge_base.as_str(),
            )
        })?;
        let Some(stored) = stored else {
            return Ok(None);
        };
        let prepared = self.prepare(repository_id, number)?;
        Ok(Some(self.ordering_view(&prepared, stored)?))
    }

    /// Dismisses a node's explanation in an ordering (or brings it back). Persisted.
    pub fn set_explanation_dismissed(
        &self,
        repository_id: RepositoryId,
        number: u64,
        ordering_id: i64,
        node_id: &str,
        dismissed: bool,
    ) -> Result<()> {
        self.store.with(|conn| {
            if store::find_by_id(conn, repository_id, number, ordering_id)?.is_none() {
                return Err(ordering_gone());
            }
            store::set_dismissed(conn, ordering_id, node_id, dismissed)
        })
    }

    /// What a follow-up on the pinned revision's ordering would cost (token counting, online).
    /// Higher when the cached conversation has probably expired.
    pub fn estimate_followup(
        &self,
        repository_id: RepositoryId,
        number: u64,
        target: &FollowUpTarget,
        question: &str,
    ) -> Result<FollowUpCostEstimate> {
        let provider = self.require_llm()?;
        let (_, stored) = self.followup_ordering(repository_id, number)?;
        let question = if question.trim().is_empty() {
            "…"
        } else {
            question.trim()
        };
        let estimate = provider
            .estimate_followup(&stored.session, &target.scope(), question, now_unix())
            .map_err(llm_failure)?;
        Ok(FollowUpCostEstimate {
            model: estimate.model.id().to_string(),
            prefix_tokens: estimate.prefix_tokens,
            total_input_tokens: estimate.total_input_tokens,
            cache_warm: estimate.cache_warm,
            assumed_output_tokens: estimate.assumed_output_tokens,
            cost: estimate.cost.total,
            pricing_date: estimate.cost.pricing_as_of,
        })
    }

    /// Asks a follow-up question about a node, a layer or the whole PR, as a continuation of the
    /// pinned revision's ordering run (same cached prefix). The answer is stored with the
    /// ordering and the call recorded with the purpose "follow-up". Spends money.
    pub fn ask_followup(
        &self,
        repository_id: RepositoryId,
        number: u64,
        target: &FollowUpTarget,
        question: &str,
    ) -> Result<FollowUp> {
        let provider = self.require_llm()?;
        let question = question.trim();
        if question.is_empty() {
            return Err(CoreError::Ordering {
                message: "Write a question first.".into(),
            });
        }
        let (prepared, stored) = self.followup_ordering(repository_id, number)?;
        if let FollowUpTarget::Node { id } = target
            && !prepared.nodes.iter().any(|node| &node.id == id)
        {
            return Err(CoreError::Ordering {
                message: "That change isn't in the revision you're reviewing.".into(),
            });
        }
        let repository = self.repository(repository_id)?;
        let context = UsageContext {
            pr: format!("{}#{number}", repository.full_name),
            revision: prepared.revision.head.to_string(),
        };

        let started = Instant::now();
        let answer = match provider.ask_followup(&stored.session, &target.scope(), question, None) {
            Ok(answer) => answer,
            Err(error) => {
                self.record_billed_failure(
                    &provider,
                    &repository.full_name,
                    number,
                    stored.session.model.id(),
                    Purpose::FollowUp,
                    &context,
                    started,
                    &error,
                );
                return Err(llm_failure(error));
            }
        };
        self.record_usage(
            &repository.full_name,
            number,
            &answer.meta.usage_record(Purpose::FollowUp, &context),
        )?;
        let id = self.store.with(|conn| {
            store::update_session(conn, stored.id, &answer.session)?;
            store::insert_followup(
                conn,
                stored.id,
                target,
                question,
                &answer.text,
                &answer.meta,
            )
        })?;
        Ok(FollowUp {
            id,
            target: target.clone(),
            question: question.to_string(),
            answer: answer.text,
            call: LlmCall::from(&answer.meta),
        })
    }

    /// Removes a follow-up answer from an ordering (its cost stays in the ledger).
    pub fn delete_followup(
        &self,
        repository_id: RepositoryId,
        number: u64,
        ordering_id: i64,
        followup_id: i64,
    ) -> Result<()> {
        self.store.with(|conn| {
            if store::find_by_id(conn, repository_id, number, ordering_id)?.is_none() {
                return Err(ordering_gone());
            }
            store::delete_followup(conn, ordering_id, followup_id)
        })
    }

    fn require_llm(&self) -> Result<SharedLlm> {
        self.llm_provider().ok_or(CoreError::LlmNotConfigured)
    }

    fn run_options(&self) -> Result<RunOptions> {
        let settings = self.llm_settings()?;
        Ok(RunOptions {
            model: settings.model,
            max_tokens: None,
            effort: None,
            cache_ttl: settings.cache_ttl,
        })
    }

    /// The pinned revision's structure, read dependencies first (the ordering run's direction),
    /// with its diff.
    fn prepare(&self, repository_id: RepositoryId, number: u64) -> Result<Prepared> {
        let followed = self.followed_pull_request(repository_id, number)?;
        let revision = self.pinned_revision(repository_id, number)?;
        let built = self.structure_at(
            repository_id,
            &revision,
            ReadingDirection::DependenciesFirst,
        )?;
        let diff = self.revision_diff(repository_id, &revision)?;
        let nodes = input::current_nodes(&built, &diff);
        Ok(Prepared {
            followed,
            revision,
            built,
            diff,
            nodes,
        })
    }

    /// The ordering generated for the pinned revision, which follow-ups continue.
    fn followup_ordering(
        &self,
        repository_id: RepositoryId,
        number: u64,
    ) -> Result<(Prepared, store::StoredOrdering)> {
        let prepared = self.prepare(repository_id, number)?;
        let stored = self
            .store
            .with(|conn| {
                store::find(
                    conn,
                    repository_id,
                    number,
                    prepared.revision.head.as_str(),
                    prepared.revision.merge_base.as_str(),
                )
            })?
            .ok_or_else(|| CoreError::Ordering {
                message: "Generate an ordering first: questions continue its conversation.".into(),
            })?;
        if !prepared.is_current(&stored) {
            return Err(CoreError::Ordering {
                message: format!(
                    "This ordering was generated for revision {}. Regenerate it to ask about the revision you're reviewing.",
                    short(&stored.head_oid)
                ),
            });
        }
        Ok((prepared, stored))
    }

    fn ordering_view(
        &self,
        prepared: &Prepared,
        stored: store::StoredOrdering,
    ) -> Result<PrOrdering> {
        let (dismissed, followups) = self.store.with(|conn| {
            Ok((
                store::dismissed(conn, stored.id)?,
                store::followups(conn, stored.id)?,
            ))
        })?;
        let carried = carry::carry_over(
            &stored.ordering,
            &stored.node_blocks,
            &prepared.nodes,
            &dismissed,
        );
        Ok(PrOrdering {
            id: stored.id,
            stale: !prepared.is_current(&stored),
            generated_for: OrderingRevision {
                head_oid: stored.head_oid,
                merge_base_oid: stored.merge_base_oid,
            },
            summary: stored.ordering.summary,
            layers: carried.layers,
            changed_nodes: carried.changed,
            unknown_ids: stored.report.unknown_ids,
            unplaced_by_model: stored.report.unplaced_ids,
            run: LlmCall::from(&stored.meta),
            followups: followups
                .into_iter()
                .map(|f| FollowUp {
                    id: f.id,
                    target: f.target,
                    question: f.question,
                    answer: f.answer,
                    call: LlmCall::from(&f.meta),
                })
                .collect(),
            cache_warm_until_unix: stored.session.cache_warm_until_unix,
        })
    }

    /// Records the usage of a failed call the API still billed (refusal, cut-off, invalid
    /// output). Best effort: the call's own error is what the reviewer needs to see.
    #[allow(clippy::too_many_arguments)]
    fn record_billed_failure(
        &self,
        provider: &SharedLlm,
        repository: &str,
        number: u64,
        model: &str,
        purpose: Purpose,
        context: &UsageContext,
        started: Instant,
        error: &LlmError,
    ) {
        let Some(usage) = error.billed_usage() else {
            return;
        };
        if let Ok(record) = UsageRecord::new(
            provider.pricing(),
            model,
            purpose,
            context,
            started.elapsed().as_millis() as u64,
            *usage,
            None,
            now_unix(),
        ) {
            let _ = self.record_usage(repository, number, &record);
        }
    }
}

/// The input, refusing a PR with nothing to send.
fn sendable_input(prepared: &Prepared) -> Result<OrderingInput> {
    let input = prepared.input();
    if input.sendable_nodes().is_empty() {
        return Err(CoreError::Ordering {
            message: "Nothing to order: this PR only changes noise files.".into(),
        });
    }
    Ok(input)
}

fn ordering_gone() -> CoreError {
    CoreError::Ordering {
        message: "That ordering doesn't exist any more (it was regenerated).".into(),
    }
}

/// An LLM failure, phrased for the reviewer.
fn llm_failure(error: LlmError) -> CoreError {
    const BILLED: &str = "The tokens it used are still billed.";
    let message = match error {
        LlmError::InvalidApiKey => {
            "The Anthropic API key was rejected. Check it in Settings › LLM.".to_string()
        }
        LlmError::RateLimited { retry_after_secs } => format!(
            "The Anthropic API is rate limiting requests. Try again {}.",
            retry_after_secs.map_or("in a minute".to_string(), |s| format!("in {s} s"))
        ),
        LlmError::Overloaded { retry_after_secs } => format!(
            "The Anthropic API is overloaded. Try again {}.",
            retry_after_secs.map_or("in a minute".to_string(), |s| format!("in {s} s"))
        ),
        LlmError::Refusal { .. } => format!("The model declined to answer. {BILLED}"),
        LlmError::MaxTokens { usage } => format!(
            "The answer was cut off at the output limit ({} tokens): this PR may be too large to order in one run. {BILLED}",
            usage.output_tokens
        ),
        LlmError::ContextWindowExceeded { .. } => {
            format!("This PR is too large for the model's context window. {BILLED}")
        }
        LlmError::EmptyAnswer { reasoning, .. } => format!(
            "The model sent back an empty answer: no summary and no notes on any change. {} {BILLED} Try again.",
            reasoning.map_or_else(
                || "It gave no reasoning.".to_string(),
                |reasoning| format!("Its reasoning: “{reasoning}”"),
            )
        ),
        LlmError::InvalidOutput { reason, .. } => format!(
            "The model returned an ordering that doesn't match the expected shape ({reason}). {BILLED} Try again."
        ),
        LlmError::Api {
            status, message, ..
        } => format!("The Anthropic API returned an error ({status}): {message}"),
        LlmError::Network(detail) => {
            return CoreError::Offline {
                message: format!(
                    "Couldn't reach the Anthropic API ({detail}). Check your connection and try again."
                ),
            };
        }
        LlmError::Protocol(detail) => {
            format!("The Anthropic API answered unexpectedly: {detail}")
        }
        LlmError::NoPricing(model) => format!(
            "The pricing table has no price for {model}. Check the prices in Settings › LLM."
        ),
        LlmError::InvalidInput(detail) => format!("Couldn't build the request: {detail}"),
    };
    CoreError::Llm { message }
}
