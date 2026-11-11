-- LLM settings and the cost ledger (spec: Implementation Decisions › LLM orchestrator, Cost
-- ledger; tickets 26 and 30). Never holds the Anthropic key: that lives in the macOS Keychain.

-- Key/value settings: `model` (a model id), `cache_ttl` (`5m` or `1h`) and `pricing_override`
-- (a JSON pricing table; absent = the bundled table).
CREATE TABLE llm_settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

-- One row per LLM call. The cost and the pricing date are the ones computed when the call
-- finished, so later price edits never rewrite history. Rows outlive the PR and its repository
-- (no foreign keys): the ledger is a record of what was spent.
CREATE TABLE llm_usage (
    id                    INTEGER PRIMARY KEY,
    created_unix          INTEGER NOT NULL,
    -- `ordering` or `follow_up`.
    purpose               TEXT NOT NULL,
    model                 TEXT NOT NULL,
    -- `owner/name`, the PR number and the revision's head OID.
    repository            TEXT NOT NULL,
    pr_number             INTEGER NOT NULL,
    revision              TEXT NOT NULL,
    duration_ms           INTEGER NOT NULL,
    input_tokens          INTEGER NOT NULL,
    cache_write_5m_tokens INTEGER NOT NULL,
    cache_write_1h_tokens INTEGER NOT NULL,
    cache_read_tokens     INTEGER NOT NULL,
    output_tokens         INTEGER NOT NULL,
    cost_input            REAL NOT NULL,
    cost_cache_write_5m   REAL NOT NULL,
    cost_cache_write_1h   REAL NOT NULL,
    cost_cache_read       REAL NOT NULL,
    cost_output           REAL NOT NULL,
    cost_total            REAL NOT NULL,
    pricing_date          TEXT NOT NULL,
    request_id            TEXT
);

CREATE INDEX llm_usage_by_pr ON llm_usage (repository, pr_number);
CREATE INDEX llm_usage_by_time ON llm_usage (created_unix);
