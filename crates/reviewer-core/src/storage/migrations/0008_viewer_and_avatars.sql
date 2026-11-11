-- Your GitHub login as R1 last reported it, so the PR list can tell your PRs apart offline.
CREATE TABLE github_viewer (
    id      INTEGER PRIMARY KEY CHECK (id = 1),
    login   TEXT NOT NULL,
    seen_at TEXT NOT NULL
);

-- Avatars cached on this machine (the image files live in `avatars/` in the data directory), so
-- they still show offline. Downloaded at most once a day per login.
CREATE TABLE avatars (
    login        TEXT PRIMARY KEY COLLATE NOCASE,
    -- The image file in `avatars/` and its media type; NULL until a download succeeded.
    file_name    TEXT,
    content_type TEXT,
    -- Where the image was last downloaded from.
    source_url   TEXT,
    -- Last download attempt, successful or not (Unix seconds).
    checked_at   INTEGER NOT NULL
);
