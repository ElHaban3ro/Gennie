CREATE TABLE plugin_scripts (
    key INTEGER PRIMARY KEY AUTOINCREMENT,
    id TEXT NOT NULL UNIQUE,
    revision INTEGER NOT NULL CHECK(revision > 0),
    bundle TEXT NOT NULL CHECK(json_valid(bundle)),
    generation TEXT CHECK(generation IS NULL OR json_valid(generation)),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE TABLE plugin_script_runs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    script_key INTEGER NOT NULL REFERENCES plugin_scripts(key) ON DELETE CASCADE,
    revision INTEGER NOT NULL,
    function TEXT NOT NULL,
    status TEXT NOT NULL CHECK(status IN ('running','ok','failed','interrupted')),
    duration_ms INTEGER CHECK(duration_ms >= 0),
    started_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);
CREATE INDEX plugin_script_runs_history ON plugin_script_runs(script_key, id DESC);
