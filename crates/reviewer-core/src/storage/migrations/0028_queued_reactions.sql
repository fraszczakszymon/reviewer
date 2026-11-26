-- Reactions go through the outbox (spec: user story 209): adding or taking back a reaction is
-- queued on this machine like a reply or a comment (offline too), and goes out with the next
-- review or "Send now" (W10).
--
-- A new kind, `reaction`: `subject_id` (the node id of the review comment, review or
-- conversation comment), `reaction` (GitHub's name: THUMBS_UP…) and `reacted` (1 adds yours,
-- 0 takes it back). One per comment and emoji: reacting again replaces it, and toggling back
-- before it's sent drops it.
--
-- SQLite can't widen a CHECK in place, so the table is rebuilt with the same ids. Dropping the
-- old table runs the foreign key actions of `adopted_review_comments.outbox_item_id` (ON DELETE
-- SET NULL) inside this transaction, so those links are kept aside and put back.
CREATE TEMP TABLE adopted_outbox_links AS
    SELECT followed_pr_id, comment_id, outbox_item_id
      FROM adopted_review_comments
     WHERE outbox_item_id IS NOT NULL;

CREATE TABLE outbox_items_rebuilt (
    id             INTEGER PRIMARY KEY,
    followed_pr_id INTEGER NOT NULL REFERENCES followed_pull_requests (id) ON DELETE CASCADE,
    kind           TEXT NOT NULL
                   CHECK (kind IN ('reply', 'resolve_action', 'comment', 'reaction')),
    -- The review thread's node id (replies and resolve actions).
    thread_id      TEXT,
    -- Markdown, as it will be sent (replies and comments).
    body           TEXT,
    -- `resolve` or `unresolve` (resolve actions, and replies with one attached).
    action         TEXT CHECK (action IN ('resolve', 'unresolve')),
    -- Reactions: what is reacted to, with which emoji, and whether it's added (1) or taken
    -- back (0).
    subject_id     TEXT,
    reaction       TEXT CHECK (reaction IN ('THUMBS_UP', 'THUMBS_DOWN', 'LAUGH', 'HOORAY',
                                            'CONFUSED', 'HEART', 'ROCKET', 'EYES')),
    reacted        INTEGER CHECK (reacted IN (0, 1)),
    created_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    updated_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    CHECK (
        (kind = 'reply' AND thread_id IS NOT NULL AND body IS NOT NULL)
        OR (kind = 'resolve_action' AND thread_id IS NOT NULL AND body IS NULL
            AND action IS NOT NULL)
        OR (kind = 'comment' AND thread_id IS NULL AND body IS NOT NULL AND action IS NULL)
        OR (kind = 'reaction' AND thread_id IS NULL AND body IS NULL AND action IS NULL
            AND subject_id IS NOT NULL AND reaction IS NOT NULL AND reacted IS NOT NULL)
    ),
    CHECK (kind = 'reaction' OR (subject_id IS NULL AND reaction IS NULL AND reacted IS NULL))
);

INSERT INTO outbox_items_rebuilt
       (id, followed_pr_id, kind, thread_id, body, action, created_at, updated_at)
SELECT id, followed_pr_id, kind, thread_id, body, action, created_at, updated_at
  FROM outbox_items;

DROP TABLE outbox_items;
ALTER TABLE outbox_items_rebuilt RENAME TO outbox_items;
CREATE INDEX outbox_items_by_pull_request ON outbox_items (followed_pr_id);

UPDATE adopted_review_comments
   SET outbox_item_id = (
           SELECT link.outbox_item_id FROM adopted_outbox_links link
            WHERE link.followed_pr_id = adopted_review_comments.followed_pr_id
              AND link.comment_id = adopted_review_comments.comment_id)
 WHERE EXISTS (
           SELECT 1 FROM adopted_outbox_links link
            WHERE link.followed_pr_id = adopted_review_comments.followed_pr_id
              AND link.comment_id = adopted_review_comments.comment_id);

DROP TABLE adopted_outbox_links;
