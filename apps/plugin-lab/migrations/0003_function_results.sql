ALTER TABLE runs ADD COLUMN full_prompt TEXT;
ALTER TABLE codex_attempts ADD COLUMN functions_json TEXT;

UPDATE runs
SET full_prompt = 'Genera un plugin para el banco de pruebas de Gennie a partir de la solicitud. Devuelve nombre, descripción de uso (entradas, dependencias y credenciales requeridas) y el código fuente completo de un script Python 3. Usa configuración externa para cualquier credencial y escribe el resultado de la tarea como JSON en stdout. Genera el código solamente. No ejecutes la tarea, no accedas a cuentas ni pidas datos reales. Si no puedes generar el plugin, devuelve las tres cadenas vacías.'
    || char(10, 10) || 'Solicitud:' || char(10) || prompt
WHERE EXISTS (SELECT 1 FROM codex_attempts WHERE run_id = runs.id);
