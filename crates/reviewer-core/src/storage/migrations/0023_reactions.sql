-- Reactions under conversation reviews and comments (R8, R9; W10 updates them): a JSON array of
-- { content, count, viewer_reacted }. Thread comments keep theirs in the cached thread JSON.
ALTER TABLE conversation_reviews ADD COLUMN reactions TEXT NOT NULL DEFAULT '[]';
ALTER TABLE conversation_comments ADD COLUMN reactions TEXT NOT NULL DEFAULT '[]';
