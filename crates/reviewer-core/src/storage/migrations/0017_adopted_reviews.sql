-- Adopting a pending review started on github.com (spec: user story 78; Implementation Decisions
-- › Publisher (pending review on GitHub); catalog operations R10, W5; ticket 19). GitHub allows
-- one pending review per user per PR: Reviewer imports yours as drafts (and queued replies), and
-- deletes it right before publishing its own, which carries them.

-- The pending review adopted on a followed PR: at most one. Deleting the row (the review was
-- deleted, submitted or replaced) releases what was imported from it: those drafts and outbox
-- items stay, as ordinary ones.
CREATE TABLE adopted_reviews (
    followed_pr_id INTEGER PRIMARY KEY
                   REFERENCES followed_pull_requests (id) ON DELETE CASCADE,
    -- The pending review's node id on GitHub.
    review_id      TEXT NOT NULL,
    -- The commit it was started at.
    commit_oid     TEXT,
    -- Its summary as written on github.com (usually empty until it's submitted).
    body           TEXT NOT NULL,
    -- How many comments it held on GitHub at the last check (new threads and replies).
    comments       INTEGER NOT NULL,
    adopted_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    checked_at     TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

-- Every comment of the adopted review that was imported, so checking again never imports it
-- twice, even after its draft or reply was edited, triaged or deleted here. A comment that starts
-- a thread became a draft; a reply to an existing thread became a queued outbox reply.
CREATE TABLE adopted_review_comments (
    followed_pr_id INTEGER NOT NULL
                   REFERENCES adopted_reviews (followed_pr_id) ON DELETE CASCADE,
    -- The review comment's node id on GitHub.
    comment_id     TEXT NOT NULL,
    -- What it became here; NULL once that was deleted (dismissed, or published).
    draft_id       INTEGER REFERENCES drafts (id) ON DELETE SET NULL,
    outbox_item_id INTEGER REFERENCES outbox_items (id) ON DELETE SET NULL,
    PRIMARY KEY (followed_pr_id, comment_id)
);

CREATE INDEX adopted_review_comments_by_draft ON adopted_review_comments (draft_id);
CREATE INDEX adopted_review_comments_by_outbox_item
    ON adopted_review_comments (outbox_item_id);
