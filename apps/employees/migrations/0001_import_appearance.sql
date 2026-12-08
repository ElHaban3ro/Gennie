-- Conserva la personalización del chat cuando existían dos nombres independientes.
UPDATE employees AS e
SET name=CASE WHEN p.name='Gennie' THEN e.name ELSE p.name END,
    avatar_png=p.avatar_png, avatar_revision=p.avatar_revision,
    updated_at=max(e.updated_at,p.updated_at)
FROM presence_assistants AS p
WHERE e.id=p.id;
-- Conserva también perfiles históricos que solo existían en el catálogo local.
INSERT INTO employees(id,name,role,provider,revision,enabled,model,effort,personality,instructions,read_files,write_files,run_commands,local_actions,updated_at,avatar_png,avatar_revision)
SELECT p.id,p.name,'bot',e.provider,1,0,e.model,e.effort,'','',0,0,0,0,p.updated_at,p.avatar_png,p.avatar_revision
FROM presence_assistants p CROSS JOIN employees e
WHERE e.id='gennie' AND NOT EXISTS(SELECT 1 FROM employees current WHERE current.id=p.id);

-- El historial conserva únicamente las identidades opacas de sus ámbitos.
ALTER TABLE presence_assistants DROP COLUMN avatar_png;
ALTER TABLE presence_assistants DROP COLUMN avatar_revision;
ALTER TABLE presence_assistants DROP COLUMN name;
ALTER TABLE presence_assistants DROP COLUMN updated_at;
ALTER TABLE presence_assistants DROP COLUMN created_at;
ALTER TABLE presence_assistants RENAME TO presence_history_scopes;
