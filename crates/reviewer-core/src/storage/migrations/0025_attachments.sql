-- Images and videos attached to comments (catalog operation R13), cached on this machine so they
-- show offline. The files live in `attachments/` in the data directory, named
-- `<key>.<extension>`, and are shared by every PR whose comments link them: they're keyed by the
-- asset's uuid, not by PR, so unfollowing a PR leaves them.
CREATE TABLE attachments (
    -- The asset's uuid, lower-cased.
    key          TEXT PRIMARY KEY,
    -- `stored`, `too_large` (never downloaded again) or `failed` (tried again after a day).
    status       TEXT NOT NULL,
    -- `image` or `video`; NULL when GitHub gave no link for it.
    kind         TEXT,
    -- The file in `attachments/` and its media type; NULL unless stored.
    file_name    TEXT,
    content_type TEXT,
    -- The file's size; for `too_large`, its size when the host said (NULL otherwise).
    bytes        INTEGER,
    -- When it was downloaded, or last tried (RFC 3339 UTC).
    fetched_at   TEXT NOT NULL
);
