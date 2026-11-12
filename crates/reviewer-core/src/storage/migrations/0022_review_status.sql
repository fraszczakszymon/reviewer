-- Where a followed PR stands with its reviewers (R6's reviewDecision, else each reviewer's latest
-- approval or change request): 'waiting', 'changes_requested' or 'approved'. NULL until the next
-- sync reads it.
ALTER TABLE pull_request_details ADD COLUMN review_status TEXT;
