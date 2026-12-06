CREATE TABLE telegram_users (
    bot_id INTEGER NOT NULL,
    user_id INTEGER NOT NULL,
    name TEXT NOT NULL,
    username TEXT,
    profile_id TEXT,
    access TEXT NOT NULL DEFAULT 'pending' CHECK (access IN ('pending','approved','blocked')),
    PRIMARY KEY (bot_id,user_id)
);

CREATE TABLE telegram_updates (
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
    state TEXT NOT NULL CHECK (state IN ('ignored','queued','processing','ready','sending','sent','uncertain','failed')),
    created_at TEXT NOT NULL DEFAULT (strftime('%Y-%m-%dT%H:%M:%fZ','now')),
    UNIQUE (bot_id,update_id),
    UNIQUE (bot_id,chat_id,message_id),
    FOREIGN KEY (bot_id,user_id) REFERENCES telegram_users(bot_id,user_id)
);

CREATE INDEX telegram_update_queue ON telegram_updates (bot_id,state,id);
CREATE INDEX telegram_context ON telegram_updates (bot_id,user_id,chat_id,topic_id,id);
