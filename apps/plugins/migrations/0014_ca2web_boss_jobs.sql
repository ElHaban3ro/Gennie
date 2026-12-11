CREATE TABLE plugin_boss_jobs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    assignment_id INTEGER NOT NULL CHECK(assignment_id > 0),
    instance_id TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK(revision > 0),
    source INTEGER NOT NULL CHECK(source >= 0),
    origin TEXT NOT NULL,
    objective TEXT NOT NULL,
    plugin_id TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'queued' CHECK(status IN ('queued','running','saved','partial','blocked','failed','interrupted')),
    detail TEXT NOT NULL DEFAULT '',
    generation TEXT CHECK(generation IS NULL OR json_valid(generation)),
    UNIQUE(instance_id,revision,source)
);
