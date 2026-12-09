ALTER TABLE assignment_monitoring_deadlines ADD COLUMN subject_field TEXT;
ALTER TABLE assignment_monitoring_notices ADD COLUMN drafting INTEGER NOT NULL DEFAULT 0 CHECK(drafting IN (0,1));
ALTER TABLE assignment_monitoring_notices ADD COLUMN draft_attempt_day TEXT;
