-- Sync (ticket 10): what the next R5 poll is compared against, and ref cleanup.

-- The head and base GitHub reported with the cached details (R6). The next poll (R5) compares its
-- head, base, base branch, state and `updatedAt` against these columns. NULL for PRs followed
-- before this migration: their latest revision stands in until the next change is stored.
ALTER TABLE pull_request_details ADD COLUMN head_ref_oid TEXT;
ALTER TABLE pull_request_details ADD COLUMN base_ref_oid TEXT;

-- When the PR's refs under `refs/reviewer/pr/<N>/` were deleted, 14 days after it was merged or
-- closed. Its stored data (details, revisions) stays, marked by this column, and it is no longer
-- polled.
ALTER TABLE followed_pull_requests ADD COLUMN refs_deleted_at TEXT;
