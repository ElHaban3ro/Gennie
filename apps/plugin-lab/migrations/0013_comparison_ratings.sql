CREATE TABLE comparison_batches (
    id INTEGER PRIMARY KEY,
    group_id INTEGER NOT NULL REFERENCES run_groups(id),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ', 'now'))
);

CREATE TABLE comparison_results (
    batch_id INTEGER NOT NULL REFERENCES comparison_batches(id),
    method TEXT NOT NULL CHECK (method IN ('codex', 'gennie', 'ca2web')),
    run_id INTEGER REFERENCES runs(id),
    function_name TEXT,
    outcome TEXT NOT NULL CHECK (outcome IN ('ok', 'failed', 'cancelled', 'not_run')),
    duration_ms INTEGER CHECK (duration_ms >= 0),
    tags_json TEXT NOT NULL CHECK (json_valid(tags_json) AND json_type(tags_json) = 'array'),
    PRIMARY KEY (batch_id, method)
);
