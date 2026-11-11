-- Ordering runs (spec: Implementation Decisions › LLM orchestrator; tickets 26–29): the cached
-- result of each ordering run, per revision, with what follow-up questions need to continue the
-- conversation, the explanations the reviewer dismissed, and the follow-up answers.
--
-- Everything belongs to the followed PR: unfollowing it (or removing its repository) deletes it.
-- What a run cost stays in `llm_usage`, which outlives the PR.

-- One ordering per revision (head and merge base). Regenerating on the same revision replaces
-- the row, and with it that run's dismissals and follow-ups.
CREATE TABLE orderings (
    id             INTEGER PRIMARY KEY,
    followed_pr_id INTEGER NOT NULL REFERENCES followed_pull_requests (id) ON DELETE CASCADE,
    -- The revision it was generated for.
    head_oid       TEXT NOT NULL,
    merge_base_oid TEXT NOT NULL,
    -- SHA-256 over the node ids and change block identities that were sent: an ordering is
    -- current only for the same revision and the same blocks.
    fingerprint    TEXT NOT NULL,
    -- JSON `reviewer_llm::Ordering` (validated: summary, layers, explanations, flags).
    ordering       TEXT NOT NULL,
    -- JSON `reviewer_llm::ValidationReport` (unknown ids rejected, nodes the model left out).
    report         TEXT NOT NULL,
    -- JSON object: node id → the block identities (`path@hash#occurrence`) it had when sent.
    -- Nodes of a later revision carry over when their blocks are the same.
    node_blocks    TEXT NOT NULL,
    -- JSON `reviewer_llm::OrderingSession`: the exact prompt prefix and reply, so follow-ups
    -- continue the same cached conversation.
    session        TEXT NOT NULL,
    -- JSON `reviewer_llm::CallMeta`: model, duration, usage and cost of the run.
    meta           TEXT NOT NULL,
    created_unix   INTEGER NOT NULL,
    UNIQUE (followed_pr_id, head_oid, merge_base_oid)
);

-- Explanations the reviewer dismissed, per ordering and node.
CREATE TABLE ordering_dismissals (
    ordering_id INTEGER NOT NULL REFERENCES orderings (id) ON DELETE CASCADE,
    node_id     TEXT NOT NULL,
    PRIMARY KEY (ordering_id, node_id)
);

-- Follow-up questions and their answers, attached to where they were asked.
CREATE TABLE ordering_followups (
    id           INTEGER PRIMARY KEY,
    ordering_id  INTEGER NOT NULL REFERENCES orderings (id) ON DELETE CASCADE,
    -- JSON `FollowUpTarget`: a node, a layer (by title) or the whole PR.
    target       TEXT NOT NULL,
    question     TEXT NOT NULL,
    -- Markdown.
    answer       TEXT NOT NULL,
    -- JSON `reviewer_llm::CallMeta`.
    meta         TEXT NOT NULL,
    created_unix INTEGER NOT NULL
);

CREATE INDEX ordering_followups_by_ordering ON ordering_followups (ordering_id);
