-- Aplica los nuevos valores iniciales a los perfiles que conservan la revisión de alta.
UPDATE employees
SET enabled=1, read_files=1, write_files=1, run_commands=1, local_actions=1,
    revision=revision+1, updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
WHERE id IN ('ca2web','ca2web_boss') AND revision=1 AND enabled=0
    AND read_files=0 AND write_files=0 AND run_commands=0 AND local_actions=0;

-- La Guía se activa como perfil de clasificación remota.
UPDATE employees
SET enabled=1, revision=revision+1, updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
WHERE id='proactivity_guide' AND revision=1 AND enabled=0;
