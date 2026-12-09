CREATE UNIQUE INDEX presence_session_owner ON presence_assistant_conversations(conversation_id,assistant_id);
ALTER TABLE presence_current_conversation RENAME TO presence_current_conversation_previous;
CREATE TABLE presence_current_conversation (
    assistant_id TEXT PRIMARY KEY NOT NULL DEFAULT 'gennie',
    id INTEGER UNIQUE DEFAULT 1,
    conversation_id INTEGER NOT NULL UNIQUE,
    FOREIGN KEY (conversation_id,assistant_id) REFERENCES presence_assistant_conversations(conversation_id,assistant_id),
    CHECK ((assistant_id='gennie' AND id IS 1) OR (assistant_id<>'gennie' AND id IS NULL))
);
INSERT INTO presence_current_conversation(id,conversation_id)
SELECT id,conversation_id FROM presence_current_conversation_previous;
DROP TABLE presence_current_conversation_previous;
