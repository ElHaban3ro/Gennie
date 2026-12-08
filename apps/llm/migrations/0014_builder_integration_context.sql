-- Contexto general derivado de pruebas reales, sin recetas ni selectores del sitio.
-- Conserva modelos, permisos, personalización y todos los perfiles ajenos al constructor.
CREATE TEMP TABLE llm_builder_guidance(text TEXT NOT NULL);
INSERT INTO llm_builder_guidance VALUES('## Comprobaciones generales de integración

Antes de concluir que falta una capacidad, distingue un límite del servicio de un límite de la herramienta. Separa la identidad completa de la vista, la condición que acredita su carga y la extracción de sus datos. Una lista vacía solo demuestra ausencia cuando la vista correspondiente terminó de cargar; un selector sin coincidencias también puede indicar carga, filtro o cambio de interfaz. Comprueba por separado vistas con datos y vacías, cambios de filtro o ruta, paginación y estabilidad de identidad.

No atribuyas automáticamente a una lectura controlada los efectos de un recorrido manual distinto. Contrasta las garantías y los efectos reales de cada vía permitida, sin ampliar la autorización. Los resultados amplios pueden recortarse al presentarlos al modelo: revisa su alcance y conserva una proyección suficiente para verificar la cobertura. No confundas lo impreso con todo lo devuelto ni una conversación agrupada con cada mensaje que contiene.

Usa el contrato vigente de las herramientas para representar el recorrido descubierto. Un recorrido manual correcto no verifica por sí solo una función reutilizable. No conviertas una optimización ni una suposición técnica propia en un requisito nuevo del usuario.');
UPDATE llm_architects
SET revision=revision+1,updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
WHERE id='plugin_builder' AND EXISTS (
    SELECT 1 FROM llm_architect_prompts
    WHERE architect_id='plugin_builder'
      AND instr(instructions,'## Comprobaciones generales de integración')=0
      AND length(instructions)+length((SELECT text FROM llm_builder_guidance))+2<=64000
);
UPDATE llm_architect_prompts
SET instructions=(SELECT text FROM llm_builder_guidance)||char(10)||char(10)||instructions
WHERE architect_id='plugin_builder'
  AND instr(instructions,'## Comprobaciones generales de integración')=0
  AND length(instructions)+length((SELECT text FROM llm_builder_guidance))+2<=64000;
DROP TABLE llm_builder_guidance;
