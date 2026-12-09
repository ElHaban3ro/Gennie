ALTER TABLE assignment_monitoring_work ADD COLUMN decision_activity TEXT
    CHECK(decision_activity IS NULL OR (stage='evaluation' AND length(decision_activity)<=2048
        AND json_type(decision_activity, '$.provider') IS 'text'
        AND json_type(decision_activity, '$.model') IS 'text'
        AND json_type(decision_activity, '$.status') IS 'text'
        AND json_type(decision_activity, '$.usage') IS 'object'));
