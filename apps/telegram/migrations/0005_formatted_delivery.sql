-- Cada parte conserva su presentación junto al recibo durable; NULL identifica texto anterior.
ALTER TABLE telegram_updates ADD COLUMN formatted_reply TEXT;
