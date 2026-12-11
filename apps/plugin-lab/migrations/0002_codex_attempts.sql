CREATE TABLE codex_attempts (
    run_id INTEGER PRIMARY KEY REFERENCES runs(id),
    model TEXT NOT NULL,
    duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),
    failure TEXT,
    name TEXT,
    description TEXT,
    source TEXT,
    CHECK (
        (failure IS NULL AND name IS NOT NULL AND description IS NOT NULL AND source IS NOT NULL)
        OR (failure IS NOT NULL AND name IS NULL AND description IS NULL AND source IS NULL)
    )
);
