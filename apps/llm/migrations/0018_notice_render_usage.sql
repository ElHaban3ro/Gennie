ALTER TABLE llm_execution_notices ADD COLUMN render_usage TEXT
    CHECK (render_usage IS NULL OR (length(render_usage)<=256 AND json_type(render_usage)='object'));
CREATE INDEX llm_execution_notice_contextual_usage
    ON llm_execution_notices(guide_attempted_at,render_attempted_at,guide_advice,render_usage)
    WHERE json_type(document,'$.guidance')='object';
