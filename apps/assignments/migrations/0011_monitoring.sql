CREATE TABLE assignment_monitoring_progress (
    policy_id TEXT PRIMARY KEY REFERENCES assignment_execution_policies(id),
    stream TEXT NOT NULL,
    document TEXT NOT NULL
);

CREATE TABLE assignment_monitoring_events (
    id INTEGER PRIMARY KEY,
    policy_id TEXT NOT NULL REFERENCES assignment_execution_policies(id),
    run_id INTEGER NOT NULL REFERENCES assignment_execution_runs(id),
    instance_id TEXT NOT NULL,
    observation_key TEXT NOT NULL,
    condition_index INTEGER NOT NULL,
    identity_key TEXT NOT NULL,
    kind TEXT NOT NULL CHECK(kind IN ('appeared','changed','absent','semantic')),
    evaluation TEXT CHECK(evaluation IN ('without_guide','queue_full','context_unavailable')),
    UNIQUE(instance_id, observation_key, condition_index)
);
CREATE INDEX assignment_monitoring_events_activity ON assignment_monitoring_events(run_id,id);

CREATE TABLE assignment_monitoring_work (
    id INTEGER PRIMARY KEY,
    event_id INTEGER NOT NULL REFERENCES assignment_monitoring_events(id),
    stage TEXT NOT NULL CHECK(stage IN ('evaluation','delivery')),
    state TEXT NOT NULL CHECK(state IN ('pending','running','done','cancelled','uncertain')),
    context TEXT,
    receipt TEXT,
    UNIQUE(event_id,stage)
);
CREATE INDEX assignment_monitoring_work_queue ON assignment_monitoring_work(state,id);
