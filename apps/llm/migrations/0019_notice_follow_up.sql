ALTER TABLE llm_execution_notices ADD COLUMN follow_up_root_run_id INTEGER
    CHECK (follow_up_root_run_id IS NULL OR follow_up_root_run_id > 0);
