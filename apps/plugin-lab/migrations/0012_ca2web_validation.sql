CREATE TABLE codex_attempts_v12 (
    run_id INTEGER PRIMARY KEY REFERENCES runs(id),
    model TEXT NOT NULL,
    duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),
    failure TEXT,
    name TEXT,
    description TEXT,
    source TEXT,
    functions_json TEXT,
    format TEXT NOT NULL CHECK (format IN ('legacy_python', 'gennie_manifest', 'lab_javascript', 'ca2web_analysis')),
    activity_json TEXT NOT NULL DEFAULT '[]',
    method TEXT NOT NULL CHECK (method IN ('codex', 'gennie', 'ca2web')),
    ca2web_analysis_json TEXT,
    ca2web_check_json TEXT,
    CHECK (format <> 'ca2web_analysis' OR method = 'ca2web'),
    CHECK (method = 'ca2web' OR (ca2web_analysis_json IS NULL AND ca2web_check_json IS NULL)),
    CHECK (
        (failure IS NULL AND name IS NOT NULL AND description IS NOT NULL AND source IS NOT NULL)
        OR (failure IS NOT NULL AND name IS NULL AND description IS NULL AND source IS NULL)
    )
);
INSERT INTO codex_attempts_v12 (run_id, model, duration_ms, failure, name, description, source, functions_json, format, activity_json, method)
SELECT run_id, model, duration_ms, failure, name, description, source, functions_json, format, activity_json, method
FROM codex_attempts;
DROP TABLE codex_attempts;
ALTER TABLE codex_attempts_v12 RENAME TO codex_attempts;
