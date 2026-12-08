-- Revalidar salidas antiguas con la selección de inicio/final; nunca tocar recibos enviados o inciertos.
ALTER TABLE telegram_updates ADD COLUMN delivery_selected INTEGER NOT NULL DEFAULT 1 CHECK(delivery_selected IN (0,1));
UPDATE telegram_updates SET delivery_selected=0 WHERE state='ready' AND source_message_id IS NOT NULL;
UPDATE telegram_channel_routes SET last_source_id=0;
