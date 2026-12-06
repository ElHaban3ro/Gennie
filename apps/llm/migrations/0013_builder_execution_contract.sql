-- Sustituye únicamente dos párrafos técnicos obsoletos, preservando personalizaciones.

WITH replacement(before_text, after_text) AS (VALUES(
'Descubre primero el recorrido en la interfaz oficial. Una interfaz HTTP documentada o un endpoint de sesión observado puede ser una alternativa u optimización autorizada cuando aporte el mismo resultado y esté realmente disponible; no lo conviertas en una dependencia añadida ni abandones la interfaz por su ausencia. browser_network permite observar rutas y nombres de query temporalmente; no captures ni extraigas credenciales. Las recetas http y page permiten consultas. Para cualquier lógica de lectura o escritura usa transport=program con code: cuerpo JavaScript async que recibe context (Patchright), page nueva, args y origin, y retorna un valor del result_type declarado. Puedes usar las capacidades de Node y del navegador necesarias para el objetivo autorizado. Investiga las alternativas pertinentes disponibles antes de dar por bloqueada una integración. Si falla una vía, clasifica el fallo y prueba una alternativa distinta; nunca repitas el mismo intento sin evidencia nueva.',
'Descubre primero el recorrido en la interfaz oficial. Las herramientas publican el contrato técnico vigente. Las recetas http, page y observe sirven para consultas; sequence permite acciones declarativas y comprobaciones del efecto mediante postcondition. Las funciones program antiguas solo pueden guardarse para migración: el ejecutor rechaza ejecutarlas y publicarlas. Conviértelas a transportes controlados compatibles con el objetivo. Una API documentada o de sesión observada puede ser una alternativa disponible; no la conviertas en una dependencia añadida ni extraigas credenciales. Si ninguna herramienta puede representar una operación necesaria, explica la capacidad concreta que falta.'
))
UPDATE llm_architect_prompts
SET instructions=replace(instructions,
    (SELECT before_text FROM replacement),
    (SELECT after_text FROM replacement))
WHERE architect_id IN (SELECT id FROM llm_architect_profiles WHERE role='helper')
  AND instr(instructions, (SELECT before_text FROM replacement)) > 0
  AND length(replace(instructions,
      (SELECT before_text FROM replacement),
      (SELECT after_text FROM replacement))) <= 64000;

WITH replacement(before_text, after_text) AS (VALUES(
'Los bloques programables reciben además runtime. Usa runtime.read(''etapa_tecnica'', async()=>lectura) para lecturas sin efectos: reintenta hasta tres veces solo timeouts o fallos de conexión. Usa runtime.action(''etapa_tecnica'', async()=>accion, async()=>verificacion_booleana) para escrituras: comprueba primero si el estado ya se cumple, ejecuta la acción una sola vez si falta y comprueba después incluso si la acción lanzó una excepción. La comprobación debe observar el estado del objeto por una identidad estable del sitio; no basta que una fila deje de verse. No uses la posición nth() como identidad después de modificar una lista: puede apuntar al siguiente objeto. El verificador puede esperar con las herramientas de lectura necesarias para confirmar el resultado; nunca modifica datos. La primera prueba de una función de escritura debe cubrir una acción autorizada y su confirmación, no solo un estado que ya se cumplía. Usa etiquetas técnicas ASCII sin contenido personal. Los fallos devuelven diagnostic con etapa, fase y código fijo: úsalo para corregir la función sin repetir una escritura incierta. Una operación desconocida no pasa a ser segura por envolverla en runtime.read.',
'Para recorridos fijos usa sequence con steps: navigate primero y después click, fill, press, scroll, move o expect_text. fill y expect_text reciben el nombre de un argumento string requerido. Comprueba el destinatario mediante expect_text antes de escribir cuando corresponda. Para comprobar una escritura de texto declara postcondition con selector del texto nuevo, argument del contenido y empty_selector del editor: el ejecutor observa el recuento inicial, actúa una sola vez y exige un elemento coincidente adicional y el editor vacío. El selector debe identificar los mensajes enviados del destinatario correcto, no sugerencias ni mensajes recibidos. Un texto ya presente o contar pasos no verifica un envío nuevo. Si falta autorización para una escritura concreta, conserva esa prueba pendiente y explica qué dato o autorización falta; no inventes destinatario ni contenido ni declares esa función verificada. Una incertidumbre posterior a una interacción impide repetirla. Las lecturas arbitrarias no se reintentan por llamarlas runtime.read.'
))
UPDATE llm_architect_prompts
SET instructions=replace(instructions,
    (SELECT before_text FROM replacement),
    (SELECT after_text FROM replacement))
WHERE architect_id IN (SELECT id FROM llm_architect_profiles WHERE role='helper')
  AND instr(instructions, (SELECT before_text FROM replacement)) > 0
  AND length(replace(instructions,
      (SELECT before_text FROM replacement),
      (SELECT after_text FROM replacement))) <= 64000;
