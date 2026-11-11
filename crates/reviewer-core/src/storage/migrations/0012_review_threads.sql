-- Review threads (catalog operation R7; ticket 14), cached so they read offline. Fetched when a
-- PR is followed and when a sync finds it changed; each refresh replaces a PR's threads wholesale.
-- Comments of the viewer's own pending review (drafts on GitHub) are never stored here.

-- One row per thread: the whole `reviewer_github::ReviewThread` as JSON (its location, resolved
-- and outdated flags, what the viewer may do with it, and its submitted comments, oldest first).
CREATE TABLE review_threads (
    followed_pr_id INTEGER NOT NULL REFERENCES followed_pull_requests (id) ON DELETE CASCADE,
    -- The thread's node id: replies (W3, W6) and resolves (W7) address it.
    id             TEXT NOT NULL,
    -- The order GitHub listed the thread in.
    position       INTEGER NOT NULL,
    thread         TEXT NOT NULL,
    PRIMARY KEY (followed_pr_id, id)
);

-- The comments of those threads, for the "new replies" badge. `seen` is set for every comment
-- cached when the PR is opened (and for everything fetched when it was followed); comments that
-- arrive later stay unseen until the PR is opened again.
CREATE TABLE review_thread_comments (
    followed_pr_id INTEGER NOT NULL REFERENCES followed_pull_requests (id) ON DELETE CASCADE,
    id             TEXT NOT NULL,
    thread_id      TEXT NOT NULL,
    -- NULL for a deleted account.
    author_login   TEXT,
    created_at     TEXT NOT NULL,
    seen           INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (followed_pr_id, id)
);

-- When R7 was last fetched for a PR. PRs followed before this migration have no row until their
-- threads are fetched for the first time.
CREATE TABLE review_thread_fetches (
    followed_pr_id INTEGER PRIMARY KEY
                   REFERENCES followed_pull_requests (id) ON DELETE CASCADE,
    fetched_at     TEXT NOT NULL
);

-- Where each thread lands on a revision (`reviewer_anchor::ThreadPlacement` as JSON), computed
-- with the anchor engine when the threads are first read on that revision. `input_hash` covers
-- what placing read besides the revision itself (the thread's location, the repository's noise
-- rules, the recorded revisions the thread was written on, and the placing rules' version), so a
-- changed input is placed again. A refresh drops the placements of threads that are gone.
CREATE TABLE review_thread_placements (
    followed_pr_id INTEGER NOT NULL REFERENCES followed_pull_requests (id) ON DELETE CASCADE,
    -- `pull_request_revisions.number`.
    revision       INTEGER NOT NULL,
    thread_id      TEXT NOT NULL,
    input_hash     TEXT NOT NULL,
    placement      TEXT NOT NULL,
    PRIMARY KEY (followed_pr_id, revision, thread_id)
);

-- When the reviewer last opened the PR in Reviewer (the "new replies" marker).
ALTER TABLE followed_pull_requests ADD COLUMN opened_at TEXT;
