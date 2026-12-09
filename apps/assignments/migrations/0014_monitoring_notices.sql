CREATE TABLE assignment_monitoring_notices (
    event_key TEXT PRIMARY KEY,
    run_id INTEGER NOT NULL REFERENCES assignment_execution_runs(id),
    document TEXT NOT NULL,
    state TEXT NOT NULL DEFAULT 'pending' CHECK(state IN ('pending','delivered','discarded')),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    confirmed_at TEXT
);
CREATE INDEX assignment_monitoring_notices_pending ON assignment_monitoring_notices(state,created_at,event_key);
CREATE INDEX assignment_monitoring_notices_run ON assignment_monitoring_notices(run_id);
