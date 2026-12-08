-- La preparación desde una ficha o recuperación histórica no autoriza activaciones de fondo.
ALTER TABLE plugin_build_jobs ADD COLUMN chat_completion INTEGER NOT NULL DEFAULT 0 CHECK(chat_completion IN (0,1));
