CREATE TABLE presence_channel_conversations (
    channel_key TEXT PRIMARY KEY NOT NULL CHECK(length(channel_key) BETWEEN 1 AND 200),
    conversation_id INTEGER NOT NULL UNIQUE REFERENCES presence_conversations(id)
);
