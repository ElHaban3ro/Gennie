CREATE TABLE tasks (
    id INTEGER PRIMARY KEY,
    title TEXT NOT NULL,
    prompt TEXT NOT NULL,
    revision INTEGER NOT NULL DEFAULT 1,
    removed INTEGER NOT NULL DEFAULT 0 CHECK (removed IN (0, 1))
);

CREATE TABLE runs (
    id INTEGER PRIMARY KEY,
    task_id INTEGER NOT NULL REFERENCES tasks(id),
    task_revision INTEGER NOT NULL,
    title TEXT NOT NULL,
    prompt TEXT NOT NULL,
    repeated_from INTEGER REFERENCES runs(id),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now'))
);

CREATE INDEX runs_by_task ON runs(task_id, id DESC);

CREATE TABLE plugins (
    id INTEGER PRIMARY KEY,
    run_id INTEGER NOT NULL REFERENCES runs(id),
    method TEXT NOT NULL CHECK (method IN ('codex', 'gennie', 'ca2web')),
    creator TEXT NOT NULL,
    model TEXT NOT NULL,
    score INTEGER NOT NULL CHECK (score BETWEEN 0 AND 10),
    duration_ms INTEGER NOT NULL CHECK (duration_ms >= 0),
    UNIQUE (run_id, method)
);

INSERT INTO tasks (title, prompt) VALUES
    ('Listar correos de Gmail', 'Obtén los cinco correos más recientes de Gmail e indica el asunto y el remitente de cada uno.'),
    ('Leer un correo de Gmail', 'Lee el correo más reciente de Gmail e indica el asunto, el remitente y un resumen breve.'),
    ('Listar chats de LinkedIn', 'Obtén los cinco chats más recientes de LinkedIn e indica el nombre y la fecha de la última actividad.'),
    ('Buscar correos en Gmail', 'Busca hasta cinco correos de Gmail cuyo asunto contenga «factura» y devuelve el asunto y la fecha.'),
    ('Consultar eventos del calendario', 'Lista los próximos tres eventos de Google Calendar con su título y hora de inicio.'),
    ('Listar archivos de Google Drive', 'Lista los cinco archivos más recientes de Google Drive con su nombre y tipo.');
