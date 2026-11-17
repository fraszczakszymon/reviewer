-- Images and videos pasted, dropped or attached into comments you write (story 194), kept on
-- this Mac until the comment goes to GitHub: publishing or Send now uploads them (W11). The file
-- is in `attachments/` like a downloaded one and indexed by `attachments` under the same key, so
-- comments show it the same way. A comment links it as
-- `https://attachments.reviewer.invalid/<key>`.
CREATE TABLE local_attachments (
    -- A fresh uuid, lower-cased.
    key           TEXT PRIMARY KEY,
    -- The PR whose comment box it was put in; GitHub keeps uploads per repository.
    repository_id INTEGER NOT NULL REFERENCES repositories (id) ON DELETE CASCADE,
    pr_number     INTEGER NOT NULL,
    -- The file's name, as it's uploaded (`Screenshot 2026-11-17 at 14.27.23.png`).
    name          TEXT NOT NULL,
    created_at    TEXT NOT NULL,
    -- GitHub's link once uploaded (`https://github.com/user-attachments/assets/<uuid>`), so it's
    -- uploaded once even when the publish fails later; NULL until then.
    uploaded_url  TEXT,
    uploaded_at   TEXT
);
