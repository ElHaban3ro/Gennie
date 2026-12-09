CREATE TABLE assignment_monitoring_inference (
    event_id INTEGER NOT NULL REFERENCES assignment_monitoring_events(id),
    kind TEXT NOT NULL CHECK(kind IN ('guide','llm')),
    day TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('reserved','budget_exhausted','finished','unconfirmed','omitted')),
    input_tokens INTEGER,
    output_tokens INTEGER,
    PRIMARY KEY(event_id,kind)
);
CREATE INDEX assignment_monitoring_inference_budget ON assignment_monitoring_inference(day,kind,state);
