ALTER TABLE telegram_updates ADD COLUMN voice_reply INTEGER NOT NULL DEFAULT 0 CHECK (voice_reply IN (0, 1));
