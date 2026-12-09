ALTER TABLE assignment_monitoring_deadlines ADD COLUMN notify_at TEXT;
ALTER TABLE assignment_monitoring_deadlines ADD COLUMN subject TEXT;

CREATE INDEX assignment_monitoring_deadlines_notify
    ON assignment_monitoring_deadlines(coalesce(notify_at,due_at),valid_until)
    WHERE active=1 AND detected_at IS NULL;
