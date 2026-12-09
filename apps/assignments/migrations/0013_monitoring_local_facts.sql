CREATE TABLE assignment_monitoring_local_facts (
    id INTEGER PRIMARY KEY,
    first_observation_run_id INTEGER NOT NULL REFERENCES assignment_execution_runs(id),
    recorded_run_id INTEGER NOT NULL REFERENCES assignment_execution_runs(id),
    latest_run_id INTEGER NOT NULL REFERENCES assignment_execution_runs(id),
    identity_key TEXT NOT NULL,
    condition_index INTEGER NOT NULL,
    kind TEXT NOT NULL CHECK(kind IN ('empty_field','inactivity')),
    fields TEXT NOT NULL,
    unchanged_since TEXT,
    CHECK((kind='inactivity')=(unchanged_since IS NOT NULL)),
    UNIQUE(first_observation_run_id,identity_key,condition_index)
);
CREATE INDEX assignment_monitoring_local_facts_recorded ON assignment_monitoring_local_facts(recorded_run_id,id);
CREATE INDEX assignment_monitoring_local_facts_latest ON assignment_monitoring_local_facts(latest_run_id,id);
