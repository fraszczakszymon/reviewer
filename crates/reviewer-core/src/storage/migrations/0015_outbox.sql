-- The outbox (spec: user stories 70–73; Implementation Decisions › Drafts and outbox, Publisher;
-- ticket 18): queued replies to review threads, resolve and unresolve actions, and top-level PR
-- comments, written offline and kept on this machine until they are sent. The next published
-- review sends them (replies inside it with W3, then resolve actions with W7 and comments with
-- W8 once it is submitted), or "Send now" does right away (W6, W7, W8).
--
-- One row per item; `kind` says which:
-- - `reply`: `thread_id` and `body`. `action`, when set, resolves or unresolves the same thread
--   once the reply is posted (the reply box's "Resolve thread").
-- - `resolve_action`: `thread_id` and `action`, on its own.
-- - `comment`: `body`, a top-level PR comment.
-- A reply that was posted but whose action failed becomes a `resolve_action` (body cleared), so
-- only what still has to be sent stays. Sent items are deleted.
--
-- Items belong to the followed PR: unfollowing it (or removing its repository) deletes them.
CREATE TABLE outbox_items (
    id             INTEGER PRIMARY KEY,
    followed_pr_id INTEGER NOT NULL REFERENCES followed_pull_requests (id) ON DELETE CASCADE,
    kind           TEXT NOT NULL CHECK (kind IN ('reply', 'resolve_action', 'comment')),
    -- The review thread's node id (replies and resolve actions).
    thread_id      TEXT,
    -- Markdown, as it will be sent (replies and comments).
    body           TEXT,
    -- `resolve` or `unresolve` (resolve actions, and replies with one attached).
    action         TEXT CHECK (action IN ('resolve', 'unresolve')),
    created_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    CHECK (
        (kind = 'reply' AND thread_id IS NOT NULL AND body IS NOT NULL)
        OR (kind = 'resolve_action' AND thread_id IS NOT NULL AND body IS NULL
            AND action IS NOT NULL)
        OR (kind = 'comment' AND thread_id IS NULL AND body IS NOT NULL AND action IS NULL)
    )
);

CREATE INDEX outbox_items_by_pull_request ON outbox_items (followed_pr_id);
