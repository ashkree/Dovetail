-- Repo fingerprints (ADR 0033): what identifies a repo across a folder move. NULL until captured.
-- root_commits: sorted, space-separated full hashes; remotes: newline-separated normalised URLs.
ALTER TABLE repos ADD COLUMN root_commits TEXT;
ALTER TABLE repos ADD COLUMN remotes TEXT;
