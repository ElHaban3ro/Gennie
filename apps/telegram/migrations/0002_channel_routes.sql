CREATE TABLE telegram_channel_routes (
    channel_key TEXT PRIMARY KEY NOT NULL,
    bot_id INTEGER NOT NULL,
    user_id INTEGER NOT NULL,
    chat_id INTEGER NOT NULL,
    topic_id INTEGER NOT NULL,
    reply_to_message_id INTEGER NOT NULL,
    last_source_id INTEGER NOT NULL DEFAULT 0,
    FOREIGN KEY (bot_id,user_id) REFERENCES telegram_users(bot_id,user_id)
);
ALTER TABLE telegram_updates ADD COLUMN reply_to_message_id INTEGER;
