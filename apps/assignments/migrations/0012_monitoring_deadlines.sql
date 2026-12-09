CREATE TABLE assignment_monitoring_deadlines (
    id INTEGER PRIMARY KEY,
    policy_id TEXT NOT NULL,
    policy_revision INTEGER NOT NULL,
    assignment_revision INTEGER NOT NULL,
    stream TEXT NOT NULL,
    identity_key TEXT NOT NULL,
    condition_index INTEGER NOT NULL,
    source_run_id INTEGER NOT NULL REFERENCES assignment_execution_runs(id),
    due_at TEXT NOT NULL,
    observed_at TEXT NOT NULL,
    valid_until TEXT NOT NULL,
    active INTEGER NOT NULL CHECK(active IN (0,1)),
    detected_at TEXT,
    detected_run_id INTEGER REFERENCES assignment_execution_runs(id),
    FOREIGN KEY(policy_id,policy_revision) REFERENCES assignment_execution_versions(policy_id,revision),
    UNIQUE(policy_id,stream,identity_key,condition_index,due_at)
);
CREATE INDEX assignment_monitoring_deadlines_due ON assignment_monitoring_deadlines(due_at,valid_until)
    WHERE active=1 AND detected_at IS NULL;
CREATE INDEX assignment_monitoring_deadlines_active ON assignment_monitoring_deadlines(policy_id,identity_key)
    WHERE active=1;
CREATE INDEX assignment_monitoring_deadlines_source ON assignment_monitoring_deadlines(source_run_id);
CREATE INDEX assignment_monitoring_deadlines_receipt ON assignment_monitoring_deadlines(detected_run_id);
