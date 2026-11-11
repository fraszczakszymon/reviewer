-- Worktrees are read live from `git worktree list` instead of being stored, so worktrees created
-- or removed after registration show up without re-registering.
DROP TABLE repository_folders;
