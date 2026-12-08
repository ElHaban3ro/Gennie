-- Materializa el comportamiento pedido sin sustituir texto propio ni preferencias.
CREATE TEMP TABLE llm_background_prompts AS
SELECT p.architect_id,p.instructions || char(10) || char(10) ||
'Delegaciones en segundo plano: después de iniciar la preparación del plugin confirma una sola vez el inicio y termina este turno. El constructor tiene su propio hilo y continúa trabajando. No esperes con plugin_build_wait ni consultes estados en bucle. El usuario puede conversar, preguntar por el avance o enviar correcciones entre medias: consulta el estado actual y responde sin volver a crear el trabajo. Al publicarse el plugin, una continuación técnica del bot completará el método y la programación ya pedidos con revisiones y permisos vigentes. No prometas activación antes de su recibo. Envía inicio y resultado final o bloqueo; no narres cada avance de fondo.' AS instructions
FROM llm_architect_prompts p JOIN llm_architect_profiles a ON a.id=p.architect_id
WHERE a.role='bot' AND instr(p.instructions,'Delegaciones en segundo plano:')=0;
DELETE FROM llm_background_prompts WHERE length(instructions)>64000;
UPDATE llm_architects SET revision=revision+1,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id IN (SELECT architect_id FROM llm_background_prompts);
UPDATE llm_architect_instances SET revision=revision+1,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE id IN (SELECT architect_id FROM llm_background_prompts);
UPDATE llm_architect_prompts SET instructions=(SELECT instructions FROM llm_background_prompts WHERE architect_id=llm_architect_prompts.architect_id) WHERE architect_id IN (SELECT architect_id FROM llm_background_prompts);
DROP TABLE llm_background_prompts;
