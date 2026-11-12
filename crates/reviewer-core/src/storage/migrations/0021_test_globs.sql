-- The repository's extra test-file globs (the Guided flow's only per-repository input besides
-- noise), a JSON array of globs on top of the built-in ones. The layer_rules column (0016) is
-- unused since the Guided flow replaced the Layers view.
ALTER TABLE repository_settings ADD COLUMN test_globs TEXT NOT NULL DEFAULT '[]';
