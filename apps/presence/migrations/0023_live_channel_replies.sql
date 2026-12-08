-- Los mensajes históricos conservan la selección previa de entrega.
ALTER TABLE presence_history ADD COLUMN live_channel_reply INTEGER NOT NULL DEFAULT 0
    CHECK (live_channel_reply IN (0,1));
