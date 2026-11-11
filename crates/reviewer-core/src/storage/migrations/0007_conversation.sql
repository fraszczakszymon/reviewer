-- PR conversation (catalog operations R8 and R9), cached so the panel works offline. The PR
-- description comes from `pull_request_details`. Each refresh replaces a PR's rows wholesale.
CREATE TABLE conversation_reviews (
    followed_pr_id INTEGER NOT NULL REFERENCES followed_pull_requests (id) ON DELETE CASCADE,
    id             TEXT NOT NULL,
    author_login   TEXT,
    author_is_bot  INTEGER NOT NULL DEFAULT 0,
    -- `PENDING`, `COMMENTED`, `APPROVED`, `CHANGES_REQUESTED` or `DISMISSED`.
    state          TEXT NOT NULL,
    body           TEXT NOT NULL,
    -- `submittedAt`, or `createdAt` when GitHub sends none.
    at             TEXT NOT NULL,
    url            TEXT NOT NULL,
    PRIMARY KEY (followed_pr_id, id)
);

CREATE TABLE conversation_comments (
    followed_pr_id INTEGER NOT NULL REFERENCES followed_pull_requests (id) ON DELETE CASCADE,
    id             TEXT NOT NULL,
    author_login   TEXT,
    author_is_bot  INTEGER NOT NULL DEFAULT 0,
    body           TEXT NOT NULL,
    at             TEXT NOT NULL,
    url            TEXT NOT NULL,
    PRIMARY KEY (followed_pr_id, id)
);

-- When the conversation was last fetched from GitHub.
CREATE TABLE conversation_fetches (
    followed_pr_id INTEGER PRIMARY KEY
                   REFERENCES followed_pull_requests (id) ON DELETE CASCADE,
    fetched_at     TEXT NOT NULL
);
