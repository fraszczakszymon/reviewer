-- Drafts (spec: Implementation Decisions › Drafts and outbox, Anchor engine; ticket 12): review
-- comments written locally, offline, and kept until they are published (ticket 17).
--
-- Each draft stores its whole anchor, as `reviewer_anchor::Anchor` serialised to JSON: the
-- revision it was written on, the path, side and line range, the commented lines with the lines
-- around them, the containing change block identity, and whether the lines are inside the diff
-- (drafts outside it publish as file-level threads with a quote and a permalink). Re-anchoring
-- (ticket 16) rewrites `anchor` and `revision` together.
--
-- Drafts belong to the followed PR: unfollowing it (or removing its repository) deletes them,
-- and the unfollow confirmation says how many unpublished drafts go with it.
CREATE TABLE drafts (
    id             INTEGER PRIMARY KEY,
    followed_pr_id INTEGER NOT NULL REFERENCES followed_pull_requests (id) ON DELETE CASCADE,
    -- The revision (`pull_request_revisions.number`) the anchor was captured on.
    revision       INTEGER NOT NULL,
    -- JSON `reviewer_anchor::Anchor`.
    anchor         TEXT NOT NULL,
    -- Markdown, as it will be sent. A ```suggestion block makes it a suggestion.
    body           TEXT NOT NULL,
    created_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE INDEX drafts_by_pull_request ON drafts (followed_pr_id);
