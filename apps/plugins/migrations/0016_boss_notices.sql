-- Un trabajo compartido por varios chats conserva cada destino original.
CREATE TABLE plugin_boss_notices (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    job_id INTEGER NOT NULL REFERENCES plugin_boss_jobs(id) ON DELETE CASCADE,
    recipient TEXT NOT NULL CHECK(json_valid(recipient)),
    accepted INTEGER NOT NULL DEFAULT 0 CHECK(accepted IN (0,1)),
    UNIQUE(job_id, recipient)
);
CREATE INDEX plugin_boss_pending ON plugin_boss_notices(id) WHERE accepted=0;
