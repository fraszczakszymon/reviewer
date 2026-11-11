-- Repository registry: one row per owner/repo, keyed on the clone's common git directory, so every
-- worktree of a clone resolves to the same repository.
CREATE TABLE repositories (
    id                INTEGER PRIMARY KEY,
    owner             TEXT NOT NULL COLLATE NOCASE,
    name              TEXT NOT NULL COLLATE NOCASE,
    common_git_dir    TEXT NOT NULL UNIQUE,
    remote_name       TEXT NOT NULL,
    remote_url        TEXT NOT NULL,
    default_branch    TEXT NOT NULL,
    -- Filled from GitHub (catalog operation R2) once the GitHub client is wired in.
    github_node_id    TEXT,
    viewer_permission TEXT,
    created_at        TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    UNIQUE (owner, name)
);

-- Local folders (the main clone and its worktrees) that point at a repository.
CREATE TABLE repository_folders (
    id            INTEGER PRIMARY KEY,
    repository_id INTEGER NOT NULL REFERENCES repositories (id) ON DELETE CASCADE,
    path          TEXT NOT NULL UNIQUE,
    added_at      TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE INDEX repository_folders_repository ON repository_folders (repository_id);
