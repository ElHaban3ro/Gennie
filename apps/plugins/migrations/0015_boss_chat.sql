-- Un trabajo pertenece a un Encargo o al chat que pidió la creación puntual.
ALTER TABLE plugin_boss_jobs RENAME TO plugin_boss_assignment_jobs;
CREATE TABLE plugin_boss_jobs (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    assignment_id INTEGER CHECK(assignment_id > 0),
    instance_id TEXT,
    revision INTEGER CHECK(revision > 0),
    source INTEGER CHECK(source >= 0),
    chat_id INTEGER CHECK(chat_id > 0),
    chat_epoch INTEGER CHECK(chat_epoch > 0),
    bot_id TEXT,
    request_key TEXT,
    origin TEXT NOT NULL,
    objective TEXT NOT NULL,
    plugin_id TEXT NOT NULL,
    status TEXT NOT NULL DEFAULT 'queued' CHECK(status IN ('queued','running','saved','partial','blocked','failed','interrupted')),
    detail TEXT NOT NULL DEFAULT '',
    generation TEXT CHECK(generation IS NULL OR json_valid(generation)),
    CHECK (
        (assignment_id IS NOT NULL AND instance_id IS NOT NULL AND revision IS NOT NULL AND source IS NOT NULL
         AND chat_id IS NULL AND chat_epoch IS NULL AND bot_id IS NULL AND request_key IS NULL)
        OR
        (assignment_id IS NULL AND instance_id IS NULL AND revision IS NULL AND source IS NULL
         AND chat_id IS NOT NULL AND chat_epoch IS NOT NULL AND bot_id IS NOT NULL AND request_key IS NOT NULL)
    ),
    UNIQUE(instance_id,revision,source),
    UNIQUE(chat_id,chat_epoch,bot_id,request_key)
);
INSERT INTO plugin_boss_jobs(id,assignment_id,instance_id,revision,source,origin,objective,plugin_id,status,detail,generation)
SELECT id,assignment_id,instance_id,revision,source,origin,objective,plugin_id,status,detail,generation
FROM plugin_boss_assignment_jobs;
DROP TABLE plugin_boss_assignment_jobs;
-- Una colección parcial se puede consultar sin habilitar el seguimiento.
ALTER TABLE plugin_script_runs ADD COLUMN complete INTEGER NOT NULL DEFAULT 1 CHECK(complete IN (0,1));
CREATE INDEX plugin_script_runs_function ON plugin_script_runs(script_key,revision,function,id DESC);
