ALTER TABLE codex_attempts ADD COLUMN format TEXT NOT NULL DEFAULT 'legacy_python'
    CHECK (format IN ('legacy_python', 'gennie_manifest'));
