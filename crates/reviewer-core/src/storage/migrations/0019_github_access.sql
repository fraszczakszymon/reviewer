-- GitHub access settings (ticket 31): how the app reaches GitHub. Never holds the token: that
-- lives in the macOS Keychain.
--
-- Key/value settings: `mode` (`gh` or `pat`; absent = `gh`) and `read_only` (`1` when the token
-- has no write permission; absent = writable).
CREATE TABLE github_access_settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
