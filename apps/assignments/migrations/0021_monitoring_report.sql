ALTER TABLE assignment_monitoring_work ADD COLUMN finished_at TEXT;
ALTER TABLE assignment_monitoring_work ADD COLUMN summary_label TEXT;
CREATE INDEX assignment_monitoring_work_finished ON assignment_monitoring_work(finished_at,event_id);
