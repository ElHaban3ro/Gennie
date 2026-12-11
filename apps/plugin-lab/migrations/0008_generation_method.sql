ALTER TABLE codex_attempts ADD COLUMN method TEXT NOT NULL DEFAULT 'codex'
CHECK (method IN ('codex', 'gennie'));
