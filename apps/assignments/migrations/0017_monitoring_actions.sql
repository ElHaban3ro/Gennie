ALTER TABLE assignment_monitoring_work ADD COLUMN action_id TEXT
    CHECK(action_id IS NULL OR (stage='delivery' AND length(action_id) BETWEEN 1 AND 64));
ALTER TABLE assignment_monitoring_work ADD COLUMN action_receipt TEXT
    CHECK(action_receipt IS NULL OR (length(action_receipt) <= 2048 AND json_valid(action_receipt)));
