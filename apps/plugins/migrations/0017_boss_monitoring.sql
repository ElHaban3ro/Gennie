-- Las preparaciones históricas y manuales no conceden permiso de programación.
ALTER TABLE plugin_boss_notices ADD COLUMN activate_monitoring INTEGER NOT NULL DEFAULT 0 CHECK(activate_monitoring IN (0,1));
-- Un reintento del aviso reutiliza el resultado original sin repetir la acción.
ALTER TABLE plugin_boss_notices ADD COLUMN activation_confirmed INTEGER CHECK(activation_confirmed IN (0,1));
