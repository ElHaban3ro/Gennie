CREATE TABLE presence_turn_outputs (
    conversation_id INTEGER NOT NULL REFERENCES presence_conversations(id),
    provider_turn_id TEXT NOT NULL,
    message_id INTEGER NOT NULL REFERENCES presence_history(id),
    PRIMARY KEY(conversation_id,provider_turn_id)
);
ALTER TABLE presence_delegation_messages ADD COLUMN state TEXT;
