-- Per-repository settings (ticket 08). A repository without a row uses the defaults.
-- Both noise lists are JSON arrays of glob patterns and empty by default: the built-in
-- patterns and .gitattributes apply with no configuration.
CREATE TABLE repository_settings (
    repository_id   INTEGER PRIMARY KEY REFERENCES repositories (id) ON DELETE CASCADE,
    -- Extra patterns that make a file noise, on top of the defaults.
    noise_patterns  TEXT NOT NULL DEFAULT '[]',
    -- Patterns that force a file not to be noise.
    noise_opt_outs  TEXT NOT NULL DEFAULT '[]'
);
