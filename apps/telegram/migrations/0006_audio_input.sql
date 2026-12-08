-- Solo referencia del adjunto; nunca se guardan bytes de audio en SQLite.
ALTER TABLE telegram_updates ADD COLUMN audio_input TEXT;
