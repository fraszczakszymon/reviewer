-- The PR author's profile name (R3/R6's `author { ... on User { name } }`), for the Overview.
-- NULL when they have none (or until the next sync reads it).
ALTER TABLE pull_request_details ADD COLUMN author_name TEXT;
