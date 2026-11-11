-- The GitHub audit log (spec: user story 80; Implementation Decisions › GitHub client; ticket 17):
-- one row per write attempt (W1–W8) the GitHub client made, recorded by its write observer
-- whether GitHub accepted it or not. Settings › GitHub access lists the recent ones.
--
-- Rows outlive the PRs they name: unfollowing a PR or removing its repository keeps its rows,
-- since the log is a record of what the app did on GitHub. Bodies are not stored whole; the
-- summary holds the target and the first ~80 characters of any text sent.
CREATE TABLE github_audit_log (
    id         INTEGER PRIMARY KEY,
    at         TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    -- The catalog operation: `W1`…`W8`.
    operation  TEXT NOT NULL,
    -- `owner/name` and PR number, when known.
    repository TEXT,
    number     INTEGER,
    -- What was sent, in short.
    summary    TEXT NOT NULL,
    succeeded  INTEGER NOT NULL,
    -- The node id GitHub created or changed (review, thread or comment), or the error.
    result     TEXT NOT NULL
);

CREATE INDEX github_audit_log_by_result ON github_audit_log (operation, result);
