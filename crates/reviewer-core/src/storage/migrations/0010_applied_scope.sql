-- Applied state across PRs and revisions (spec: Implementation Decisions › Review state and
-- Revision tracker; tickets 09 and 11). Local only: never sent to GitHub.

-- Which applied records count for a PR of the repository: `repository` (blocks applied in any of
-- its PRs, the default, because stacks are merged into their bottom PR) or `samePr`.
ALTER TABLE repositories
    ADD COLUMN applied_scope TEXT NOT NULL DEFAULT 'repository'
        CHECK (applied_scope IN ('repository', 'samePr'));

-- The PR's title when the block was applied, for the "applied in #4" badge's tooltip once the PR
-- is no longer followed (a followed PR's current title wins).
ALTER TABLE applied_blocks ADD COLUMN pr_title TEXT;

-- Un-applying a block that is applied through another PR: a local override for this PR only, so
-- the other PR keeps its state. Applying the block in this PR again removes the override.
CREATE TABLE applied_overrides (
    id            INTEGER PRIMARY KEY,
    repository_id INTEGER NOT NULL REFERENCES repositories (id) ON DELETE CASCADE,
    pr_number     INTEGER NOT NULL,
    path          TEXT NOT NULL,
    hash          TEXT NOT NULL,
    occurrence    INTEGER NOT NULL,
    created_at    TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    UNIQUE (repository_id, pr_number, path, hash, occurrence)
);

-- Blocks of a PR that **reopened** when the review moved to another revision: a new identity in
-- the region of a block that was applied in the previous pinned revision. `previous` is the
-- normalized text applied then, so the viewer can show a diff of the diffs; the source columns say
-- where it had been applied. Applying the block again deletes its row; the next move replaces the
-- PR's rows.
CREATE TABLE reopened_blocks (
    id                INTEGER PRIMARY KEY,
    repository_id     INTEGER NOT NULL REFERENCES repositories (id) ON DELETE CASCADE,
    pr_number         INTEGER NOT NULL,
    path              TEXT NOT NULL,
    hash              TEXT NOT NULL,
    occurrence        INTEGER NOT NULL,
    previous          TEXT NOT NULL,
    source_pr_number  INTEGER NOT NULL,
    source_revision   INTEGER NOT NULL,
    source_head_oid   TEXT NOT NULL,
    source_applied_at TEXT NOT NULL,
    reopened_at       TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    UNIQUE (repository_id, pr_number, path, hash, occurrence)
);
