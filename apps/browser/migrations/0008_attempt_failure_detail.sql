ALTER TABLE browser_web_attempts ADD COLUMN failure_detail TEXT
    CHECK (failure_detail IS NULL OR (length(failure_detail) <= 800 AND json_valid(failure_detail) AND json_type(failure_detail) = 'object'));
