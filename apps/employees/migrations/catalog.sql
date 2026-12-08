-- Catálogo unificado. Las tablas históricas conservan las referencias de los recibos.
CREATE TABLE employees (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL CHECK(length(trim(name)) BETWEEN 1 AND 200),
    role TEXT NOT NULL,
    provider TEXT NOT NULL,
    revision INTEGER NOT NULL CHECK(revision > 0),
    enabled INTEGER NOT NULL CHECK(enabled IN (0,1)),
    model TEXT NOT NULL,
    effort TEXT,
    personality TEXT NOT NULL CHECK(length(personality) <= 4000),
    instructions TEXT NOT NULL CHECK(length(instructions) <= 64000),
    read_files INTEGER NOT NULL CHECK(read_files IN (0,1)),
    write_files INTEGER NOT NULL CHECK(write_files IN (0,1) AND write_files <= read_files),
    run_commands INTEGER NOT NULL CHECK(run_commands IN (0,1)),
    local_actions INTEGER NOT NULL CHECK(local_actions IN (0,1) AND local_actions <= run_commands),
    updated_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    avatar_png BLOB CHECK (avatar_png IS NULL OR (typeof(avatar_png)='blob' AND length(avatar_png) BETWEEN 1 AND 1048576)),
    avatar_revision INTEGER NOT NULL DEFAULT 0 CHECK(avatar_revision >= 0)
);
INSERT INTO employees(id,name,role,provider,revision,enabled,model,effort,personality,instructions,read_files,write_files,run_commands,local_actions,updated_at)
SELECT a.id,a.name,a.role,a.provider,a.revision,a.enabled,a.model,a.effort,p.personality,p.instructions,a.read_files,a.write_files,a.run_commands,a.local_actions,a.updated_at
FROM llm_architect_profiles a JOIN llm_architect_prompts p ON p.architect_id=a.id;
