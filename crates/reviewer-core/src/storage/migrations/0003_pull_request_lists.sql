-- The last loaded PR list of each repository and filter, so it stays visible offline.
CREATE TABLE pull_request_lists (
    repository_id INTEGER NOT NULL REFERENCES repositories (id) ON DELETE CASCADE,
    -- `reviewRequested`, `mine`, `involvesMe` or `allOpen`.
    filter        TEXT NOT NULL,
    loaded_at     TEXT NOT NULL,
    -- Open PRs in the repository when the list was loaded (R3), whatever the filter.
    open_count    INTEGER NOT NULL,
    PRIMARY KEY (repository_id, filter)
);

-- One row per PR in a loaded list, in list order. `entry` is the PR as the list shows it (JSON,
-- written by reviewer-core); it's a cache, so an entry that no longer decodes is dropped.
CREATE TABLE pull_request_list_entries (
    repository_id  INTEGER NOT NULL,
    filter         TEXT NOT NULL,
    position       INTEGER NOT NULL,
    number         INTEGER NOT NULL,
    -- 0 for a PR listed only because a matching PR is stacked on it.
    matches_filter INTEGER NOT NULL,
    entry          TEXT NOT NULL,
    PRIMARY KEY (repository_id, filter, position),
    FOREIGN KEY (repository_id, filter)
        REFERENCES pull_request_lists (repository_id, filter) ON DELETE CASCADE
);
