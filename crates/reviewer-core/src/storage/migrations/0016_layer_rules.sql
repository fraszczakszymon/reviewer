-- Per-repository layer rules (ticket 22). NULL (the default) means the detected preset; otherwise
-- a JSON array of {name, globs}, in reading order (top = read first).
ALTER TABLE repository_settings ADD COLUMN layer_rules TEXT;
