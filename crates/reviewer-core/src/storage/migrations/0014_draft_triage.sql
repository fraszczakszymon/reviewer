-- Re-anchoring drafts (spec: user stories 13, 59–63; Implementation Decisions › Anchor engine;
-- ticket 16). Moving a review to another revision re-anchors every draft of the PR onto it:
-- carried drafts get their new anchor and revision at once; the rest keep the anchor they were
-- written at and wait for the reviewer's triage, with what the anchor engine found.
--
-- A draft needs triage while it isn't a general PR comment and its `revision` isn't the PR's
-- pinned revision (derived, never stored, so drafts written before this migration on an older
-- revision need triage too).

-- What re-anchoring the draft onto revision `triage_revision` found, as JSON: a suggestion
-- (probable) or why it can't be placed (orphaned). Stale once the review moves again; the next
-- re-anchoring replaces it. NULL when nothing is waiting.
ALTER TABLE drafts ADD COLUMN triage_revision INTEGER;
ALTER TABLE drafts ADD COLUMN triage TEXT;

-- 1 once the reviewer turned an orphaned draft into a general PR comment: it keeps the anchor it
-- was written at (its original file and line reference), is never re-anchored again, and
-- publishing appends it to the review summary.
ALTER TABLE drafts ADD COLUMN general INTEGER NOT NULL DEFAULT 0;

-- The last re-anchoring of a followed PR's drafts, for the triage summary ("5 drafts carried over
-- automatically"). One row per PR, replaced by every move.
CREATE TABLE draft_reanchorings (
    followed_pr_id INTEGER PRIMARY KEY
                   REFERENCES followed_pull_requests (id) ON DELETE CASCADE,
    -- The pinned revision before the move; NULL when drafts caught up later (re-anchored when
    -- triage was opened).
    from_revision  INTEGER,
    -- The revision the drafts were re-anchored onto (the pinned one, at the time).
    to_revision    INTEGER NOT NULL,
    carried        INTEGER NOT NULL,
    probable       INTEGER NOT NULL,
    orphaned       INTEGER NOT NULL,
    reanchored_at  TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);
