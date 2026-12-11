ALTER TABLE comparison_results ADD COLUMN error TEXT;
ALTER TABLE comparison_results ADD COLUMN arguments_json TEXT;
ALTER TABLE comparison_results ADD COLUMN test_activity_json TEXT;

CREATE TABLE comparison_evidence (
    batch_id INTEGER NOT NULL REFERENCES comparison_batches(id),
    run_id INTEGER NOT NULL REFERENCES runs(id),
    task_id INTEGER NOT NULL,
    task_revision INTEGER NOT NULL,
    task_title TEXT NOT NULL,
    task_prompt TEXT NOT NULL,
    full_prompt TEXT,
    model TEXT NOT NULL,
    generation_duration_ms INTEGER NOT NULL,
    generation_error TEXT,
    format TEXT NOT NULL,
    plugin_name TEXT,
    plugin_description TEXT,
    manifest TEXT,
    functions_json TEXT,
    generation_activity_json TEXT,
    analysis_json TEXT,
    check_json TEXT,
    PRIMARY KEY (batch_id, run_id)
);

CREATE VIEW comparison_dataset AS
SELECT r.batch_id, b.group_id, b.created_at, r.run_id, r.method, r.function_name,
       r.outcome, r.duration_ms, r.tags_json, r.error, r.arguments_json, r.test_activity_json,
       e.task_id, e.task_revision, e.task_title, e.task_prompt, e.full_prompt,
       e.model, e.generation_duration_ms, e.generation_error, e.format, e.plugin_name,
       e.plugin_description, e.manifest, e.functions_json, e.generation_activity_json,
       e.analysis_json, e.check_json
FROM comparison_results r
JOIN comparison_batches b ON b.id = r.batch_id
LEFT JOIN comparison_evidence e ON e.batch_id = r.batch_id AND e.run_id = r.run_id;
