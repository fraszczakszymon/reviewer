-- The symbol index (story 197): the definitions of every source file at a followed PR's pinned
-- head, stored by blob, so a file's content is parsed once whatever revision or PR shows it.

CREATE TABLE symbol_blobs (
    repository_id INTEGER NOT NULL REFERENCES repositories (id) ON DELETE CASCADE,
    blob_oid      TEXT NOT NULL,
    -- `reviewer_structure::DEFINITIONS_VERSION` when it was read: blobs read by an older one are
    -- read again.
    version       INTEGER NOT NULL,
    -- The last time an index used it: blobs no index used for 30 days go.
    used_at       TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
    PRIMARY KEY (repository_id, blob_oid)
);

CREATE TABLE symbol_definitions (
    repository_id INTEGER NOT NULL,
    blob_oid      TEXT NOT NULL,
    name          TEXT NOT NULL,
    qualified     TEXT NOT NULL,
    -- `reviewer_structure::DefinitionKind::as_str`.
    kind          TEXT NOT NULL,
    start_line    INTEGER NOT NULL,
    end_line      INTEGER NOT NULL,
    FOREIGN KEY (repository_id, blob_oid) REFERENCES symbol_blobs (repository_id, blob_oid)
        ON DELETE CASCADE
);

CREATE INDEX symbol_definitions_by_blob ON symbol_definitions (repository_id, blob_oid);
