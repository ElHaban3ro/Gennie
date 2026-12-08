-- El ingreso procesado no equivale a una respuesta enviada. Cada salida tiene su recibo.
CREATE TABLE telegram_updates_next (
    id INTEGER PRIMARY KEY,
    bot_id INTEGER NOT NULL,
    update_id INTEGER NOT NULL,
    user_id INTEGER,
    chat_id INTEGER,
    topic_id INTEGER,
    message_id INTEGER,
    input TEXT,
    reply TEXT,
    remember INTEGER NOT NULL DEFAULT 0 CHECK (remember IN (0,1)),
    reset INTEGER NOT NULL DEFAULT 0 CHECK (reset IN (0,1)),
    output_message_id INTEGER,
    available_at INTEGER NOT NULL DEFAULT 0,
    retry_allowed INTEGER NOT NULL DEFAULT 1 CHECK (retry_allowed IN (0,1)),
    state TEXT NOT NULL CHECK (state IN ('ignored','queued','processing','processed','ready','sending','sent','uncertain','failed')),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    reply_to_message_id INTEGER,
    source_message_id INTEGER,
    source_part INTEGER,
    UNIQUE (bot_id,update_id),
    UNIQUE (bot_id,chat_id,message_id),
    UNIQUE (bot_id,source_message_id,source_part),
    FOREIGN KEY (bot_id,user_id) REFERENCES telegram_users(bot_id,user_id)
);
INSERT INTO telegram_updates_next
SELECT id,bot_id,update_id,user_id,chat_id,topic_id,message_id,input,reply,remember,reset,output_message_id,
       available_at,retry_allowed,state,created_at,reply_to_message_id,
       CASE WHEN update_id<0 THEN (-update_id)/16 END,
       CASE WHEN update_id<0 THEN (-update_id)%16 END
FROM telegram_updates;
DROP TABLE telegram_updates;
ALTER TABLE telegram_updates_next RENAME TO telegram_updates;
CREATE INDEX telegram_update_queue ON telegram_updates (bot_id,state,id);
CREATE INDEX telegram_context ON telegram_updates (bot_id,user_id,chat_id,topic_id,id);
-- Evitar reenviar respuestas que la versión anterior ya entregó agregadas al terminar.
ALTER TABLE telegram_channel_routes ADD COLUMN legacy_inline_before TEXT;
UPDATE telegram_channel_routes SET legacy_inline_before=strftime('%Y-%m-%dT%H:%M:%fZ','now');
