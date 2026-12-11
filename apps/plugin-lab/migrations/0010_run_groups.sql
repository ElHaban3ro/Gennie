CREATE TABLE run_groups (
    id INTEGER PRIMARY KEY
);

ALTER TABLE runs ADD COLUMN group_id INTEGER REFERENCES run_groups(id);

CREATE INDEX runs_by_group ON runs(group_id, id) WHERE group_id IS NOT NULL;
