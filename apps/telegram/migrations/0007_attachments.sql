-- Archivos del chat; los bytes se guardan en un directorio privado, no en SQLite.
CREATE TABLE telegram_attachments (
    id INTEGER PRIMARY KEY,
    channel_key TEXT NOT NULL REFERENCES telegram_channel_routes(channel_key),
    direction TEXT NOT NULL CHECK(direction IN ('incoming','outgoing')),
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    mime_type TEXT NOT NULL,
    path TEXT NOT NULL,
    caption TEXT NOT NULL DEFAULT '',
    bytes INTEGER NOT NULL CHECK(bytes>0),
    digest TEXT NOT NULL,
    dedupe_key TEXT NOT NULL,
    UNIQUE(channel_key,direction,dedupe_key)
);
ALTER TABLE telegram_updates ADD COLUMN media_input TEXT;
ALTER TABLE telegram_updates ADD COLUMN attachment_id INTEGER REFERENCES telegram_attachments(id);
