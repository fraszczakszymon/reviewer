-- Followed PRs: kept locally (refs under `refs/reviewer/pr/<N>/` in the clone) and synced.
CREATE TABLE followed_pull_requests (
    id              INTEGER PRIMARY KEY,
    repository_id   INTEGER NOT NULL REFERENCES repositories (id) ON DELETE CASCADE,
    number          INTEGER NOT NULL,
    -- The revision the review is pinned to (`pull_request_revisions.number`).
    pinned_revision INTEGER NOT NULL,
    followed_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    -- Last time the PR was fetched from GitHub and its remote.
    last_synced_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    UNIQUE (repository_id, number)
);

-- Every observed (head, base, merge-base) state of a followed PR, numbered per PR from 1. The
-- head of revision n is kept alive by `refs/reviewer/pr/<N>/rev/<n>`.
CREATE TABLE pull_request_revisions (
    followed_pr_id INTEGER NOT NULL REFERENCES followed_pull_requests (id) ON DELETE CASCADE,
    number         INTEGER NOT NULL,
    head_oid       TEXT NOT NULL,
    base_oid       TEXT NOT NULL,
    merge_base_oid TEXT NOT NULL,
    -- The base branch at the time (retargets change it).
    base_ref_name  TEXT NOT NULL,
    fetched_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (followed_pr_id, number)
);

-- PR details (catalog operation R6), cached so the PR can be reviewed offline.
CREATE TABLE pull_request_details (
    followed_pr_id      INTEGER PRIMARY KEY
                        REFERENCES followed_pull_requests (id) ON DELETE CASCADE,
    node_id             TEXT NOT NULL,
    title               TEXT NOT NULL,
    body                TEXT NOT NULL,
    url                 TEXT NOT NULL,
    author_login        TEXT,
    author_is_bot       INTEGER NOT NULL DEFAULT 0,
    -- `OPEN`, `CLOSED` or `MERGED`.
    state               TEXT NOT NULL,
    is_draft            INTEGER NOT NULL,
    base_ref_name       TEXT NOT NULL,
    head_ref_name       TEXT NOT NULL,
    is_cross_repository INTEGER NOT NULL,
    -- `owner/name` of the head repository (the fork for cross-repository PRs); NULL when the
    -- fork was deleted.
    head_repository     TEXT,
    head_repository_url TEXT,
    -- JSON array of `{ "name", "color" }`.
    labels              TEXT NOT NULL,
    created_at          TEXT NOT NULL,
    updated_at          TEXT NOT NULL,
    merged_at           TEXT,
    closed_at           TEXT,
    fetched_at          TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);
