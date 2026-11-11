-- Applied state (spec: Implementation Decisions › Review state). One row per change block the
-- reviewer applied in a PR, keyed on the block identity (path, hash of the normalized block,
-- occurrence) within the repository. Local only: never sent to GitHub.
--
-- Rows belong to the repository, not to the followed PR, so they outlive unfollowing: blocks
-- read in a PR that was merged and unfollowed can still match in other PRs (repository-wide
-- matching, ticket 09), and following a PR again restores its progress.
CREATE TABLE applied_blocks (
    id            INTEGER PRIMARY KEY,
    repository_id INTEGER NOT NULL REFERENCES repositories (id) ON DELETE CASCADE,
    -- Where the block was applied: the PR and its pinned revision at the time. The revision's
    -- head is kept too, because revision numbers start again if a PR is followed again.
    pr_number     INTEGER NOT NULL,
    revision      INTEGER NOT NULL,
    head_oid      TEXT NOT NULL,
    -- The block identity.
    path          TEXT NOT NULL,
    hash          TEXT NOT NULL,
    occurrence    INTEGER NOT NULL,
    -- `text`, `binary`, `pureRename`, `metadata` or `noise`.
    kind          TEXT NOT NULL,
    -- The normalized block the hash was computed from, so a block that reopens in a newer
    -- revision can show what changed since it was applied (a diff of diffs, ticket 11).
    normalized    TEXT NOT NULL,
    applied_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    UNIQUE (repository_id, pr_number, path, hash, occurrence)
);

-- Repository-wide matching looks blocks up by identity across every PR of the repository.
CREATE INDEX applied_blocks_by_identity ON applied_blocks (repository_id, path, hash, occurrence);
