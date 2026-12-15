# D-032 — Resultados de Encargos entregados por el bot

29 de octubre de 2026. Continuación de D-029 y D-031. La entrega de cada resultado se elige expresamente al configurar su ejecución. En el formulario empieza apagada y no cambia políticas existentes; una petición de informe o aviso desde el chat permite elegir ese mismo chat al activar la ejecución. Es un canal durable para informar hechos; la selección contextual opt in se describe en D-034.

## Propiedad y consentimiento

Assignments añade 0007 (namespace events) para su outbox; 0001..0006 son inmutables. La política guarda opcionalmente el destino completo validado por bootstrap: conversación, bot, época e hilo de proveedor. Ausencia significa sin avisos. Abrir el formulario consulta el destino sin conectar al proveedor ni inferir; el usuario decide si comparte resultados y contexto con el modelo configurado del bot. Guardar vuelve a comprobar ese destino y rechaza un chat borrado/reabierto. Para los informes solicitados desde el chat, `assignments_execution_activate` conserva el consentimiento de esa petición y deriva el destino del hilo emisor real. El modelo no proporciona destinatario, época ni hilo arbitrarios. La petición activa solo su configuración con revisiones vigentes; no concede avisos ni permisos a otras políticas.

La política captura ese consentimiento por ocurrencia. Los resultados de ejecuciones ya iniciadas pueden llegar después de pausar o cambiar la configuración; no se reenvía el efecto. La interfaz lo explica. Eliminar el encargo conserva su actividad anterior y también lo informa. No se elige otra sesión al terminar ni se cambia la sesión activa del usuario.

El ejecutor es un módulo determinista, no un arquitecto helper nuevo. Bootstrap adapta su Notice al Update tipado de llm::notices. No se usan identidades, trabajos o tablas del constructor para representarlo. LLM 0008 posee el inbox de estos hechos y Presence 0017 la atribución del mensaje; no modifica 0005..0007 de llm ni 0001..0016 de presence. Los módulos conservan su SQL y la conexión compartida; kernel no recibe datos nuevos.

## Transacciones y recuperación

Terminar el intento y crear su aviso confirman en la misma transacción. La clave assignment-execution:run_id es estable; documento y destino son inmutables. Se incluyen referencia de instancia/política/revisión, fecha, estado y razón fija. Solo un éxito informado puede incluir la observación de la función, limitada a 131.072 caracteres, de acuerdo con el resultado acotado persistido; ausencia, truncamiento u omisión se conservan. Un resultado incierto no pasa IDs internos del diario MCP al prompt. No se guardan errores libres.

El mismo Runner entrega pendientes antes de atender próximas ocurrencias. El receptor confirma su inbox antes de retirar el pendiente del productor. Una respuesta perdida o fallo al confirmar el ACK repite solo la recepción idempotente, nunca la función. Con receptor apagado o inbox lleno, conserva el outbox y las ejecuciones autorizadas siguen según su política. El contador de la ficha dice entrega pendiente de confirmar, no afirma que un mensaje ya llegó al usuario.

Si Plugins está apagado pero Assignments y conversación siguen activos, el Runner atiende únicamente el outbox: no avanza ni despacha funciones, expone runner_active=false y mantiene exclusión de instancia. Si también está apagada conversación, queda la vista pasiva. Activar módulos sigue requiriendo reinicio; no se habilitan automáticamente. El calendario conserva sus reglas de retraso al volver a habilitar ejecución.

La recuperación solo considera reservas interrumpidas: running se vuelve uncertain y reserved se cancela, con su aviso en la misma transacción cuando estaba autorizado. No recorre ni comunica retrospectivamente todo el historial. Un fallo al guardar resultado/outbox revierte ambos; recuperar no repite el efecto. Los avisos independientes no se sobrescriben por llegar otro más reciente. La cola en memoria es acotada; el inbox comparte límite de 512 pendientes con el constructor. El outbox durable puede crecer como el diario si el consumidor no está disponible; no se promete entrega inmediata ni espacio ilimitado.

## Mediación y mensaje

El worker serial existente del bot atiende constructor y ejecuciones; no se crea otro worker, proceso permanente, HTTP ni bus. Para redactar usa el perfil real del bot en sesión efímera, las mismas restricciones sin herramientas/archivos/comandos/búsqueda y treinta segundos por turno. Solo recibe contexto acotado de la sesión de origen y su observación de función como datos no confiables. El prompt distingue éxito informado, rechazo, omisión, cancelación e incertidumbre; no afirma verificación externa ni autoriza reintentos.

Antes de inferencia reserva configuración/revisión, fecha y estado. Guarda duración y salida JSON validada (hasta 6.000 caracteres para el informe de resultado; los avances de delegaciones y las decisiones contextuales conservan su límite de 1.200), sin calcular coste o tokens inventados. Error, interrupción o fallo posterior al modelo no originan otra inferencia automática: conserva una salida ya redactada o registra el resultado en Actividad. Al cerrar se rechazan entradas nuevas, cancela el hijo propio y une el worker antes de SQLite; la redacción interrumpida queda registrada en Actividad.

Presence revalida conversación/bot/época/hilo al confirmar mensaje assistant, referencia y recibo del inbox en una sola transacción prestada. Borrar y reabrir la sesión invalida resultados viejos sin resucitar contenido. La entrega no copia literalmente el texto de un helper ni convierte datos de una herramienta en instrucciones. El bot principal permanece obligatorio/habilitado por contrato; apagar el módulo de conversación es el control real de lifecycle.

## Seguimiento continuo de tareas

Al crear por chat un plan con `follow_up`, plazos y avisos locales, Gennie debe elegir explícitamente `monitoring.task_updates`. Con `false` conserva las alarmas concretas. Con `true` añade el vencimiento sin anticipación si falta y mantiene los preavisos. El plan necesita un único criterio de fecha y estado pendiente. Los encargos anteriores conservan su alcance.

Una lectura completa con identidades estables y sin ambigüedades permite un resumen inicial de pendientes y otro cuando se incorporan o reabren tareas, cambia una fecha visible o una tarea deja de figurar pendiente. Cada resumen incluye los recuentos y hasta tres ejemplos de pendientes con título permitido, ordenados por vencimiento, con la fecha local cuando consta. Una desaparición no acredita una tarea completada. Las lecturas idénticas no generan otro resumen. Los plazos mantienen sus propios avisos. Una lectura posterior sustituye la vigencia del resumen anterior. El permiso del Guía y los permisos para actuar permanecen intactos.

## Plantillas locales de seguimiento

El plan `monitoring` v1 puede autorizar un aviso contextual al chat con la opción histórica `notify_template`. El Asistente redacta el mensaje completo a partir de hechos estructurados. Esta ruta abarca vencimientos, cambios, campos vacíos, inactividad, novedades semánticas seleccionadas y fallos operativos. `template_style=question` pide una pregunta ligada a la tarea. Las claves históricas se conservan para leer las políticas existentes.

Las [condiciones de vencimiento](assignment-execution.md#vencimientos-locales) permiten avisar con anticipación y al vencer. Proactividad encarga al Asistente informar o dar seguimiento y aporta la fuente, la fecha en la zona acordada, la fase y el título observado cuando está autorizado. Los avisos anticipados caducan al vencer la tarea. Para los avisos informativos de plazo, el Asistente redacta dos opciones en el mismo turno desde el primer aviso. Propone un paso útil según el asunto, sin hacer preguntas ni asumir que un pendiente sigue sin resolverse fuera de la aplicación. Para las preguntas redacta dos opciones cuando hay avisos ya entregados de la misma revisión y sesión. Gennie elige una redacción válida dando preferencia a una apertura y una posición de la pregunta distintas de las recientes.

Encargos conserva el hecho y su clave. El buzón durable revalida el origen y la vigencia antes del turno y al guardar el mensaje. LLM confirma juntos el recibo, el estado en Encargos y el mensaje de Presence. Si falla la redacción de un aviso informativo de vencimiento con asunto y fecha confirmados, el host puede entregar esos datos con un texto breve. Las preguntas, los turnos interrumpidos y los otros hallazgos sin redacción quedan en Actividad. Los textos fijos históricos solo se consultan para recuperar recibos de mensajes ya entregados.

Si una lectura detecta a la vez un vencimiento y una oportunidad sobre el mismo elemento, un encargo que autoriza ambos avisos en modo pregunta puede enviar un solo mensaje con el plazo y una oferta de ayuda concreta. La oportunidad espera el resultado de esa entrega. Si el mensaje se confirma, el detalle registra que quedó cubierta por el aviso de vencimiento. Si falla la entrega, el escalamiento puede continuar por su ruta. Las oportunidades de otras tareas se procesan independientemente.

La incorporación al contexto del proveedor se hace con el siguiente envío explícito según D-033.

## Escalamiento de una novedad

Encargos confirma la elección `escalate` de Decisions junto con un trabajo de entrega. Bootstrap pasa la referencia y los campos consentidos de la novedad al buzón local. Cada escalamiento vigente reserva un solo turno para redactar el mensaje en la voz de Gennie. Actividad conserva el recibo de la elección. La entrega revalida el origen y la política. La clave de cada novedad protege la entrega al reabrir. El buzón conserva el recibo y elimina el contexto de la fuente al tomarlo.

Una oportunidad individual de `relevant_item` pide una intervención contextual. Si falta un dato que cambia el siguiente paso, Gennie ofrece ayuda y pregunta por ese dato. Con información suficiente propone un paso concreto. Cuando el turno de redacción se omite o falla, la oportunidad conserva su recibo en Actividad.

Si la oportunidad incluye una fecha autorizada de una condición de vencimiento, Gennie incorpora el plazo en la zona del encargo. En avisos individuales el host antepone el plazo y señala la cercanía durante los quince minutos anteriores. Los días completos conservan únicamente la fecha. En avisos agrupados, el host ordena los asuntos detallados con hora confirmada según su cercanía al redactar y calcula cuántos minutos faltan. La redacción abre con lo que requiere atención, usa el título y las notas autorizadas para distinguir una actividad de un plazo y aplica las preferencias del criterio del encargo. Puede omitir la pregunta si no hace falta decidir un paso.

Los escalamientos llevan el nombre de la fuente guardado en el plan. El Asistente lo integra al situar el pendiente o presentar el resumen. El recibo distingue el fallo del turno, el formato inválido y la omisión de la fuente. Si falla la redacción de una oportunidad individual que ya tenía un plazo confirmado y autorizado, el host puede entregar fuente, asunto y plazo en el chat autorizado. El respaldo no añade preguntas, promesas ni otra inferencia. Los demás fallos quedan en Actividad. Los permisos se revisan al entregar.

Cuando una lectura produce varias oportunidades de `relevant_item` para el mismo encargo, el trabajador congela un solo resumen en la primera entrega de esa revisión. Los demás recibos conservan la elección y el estado agrupado en Actividad. El resumen incluye hasta tres sugerencias con contexto y puede nombrar hasta otros siete asuntos en la misma entrega. El Asistente redacta el mensaje completo en un turno, incluida la pregunta final que permite escoger un asunto. Reabrir recupera el resumen con la misma clave y el mismo contenido.

## Interfaz

ChatEntry.execution mantiene identidad/revisión/run_id y estado original como metadatos distintos de delegation o de una llamada MCP de ese turno. Debajo de la burbuja se muestra estado del host y «Ver ejecución del encargo», conservando materiales, tipografía y navegación. Una sesión distinta de la activa conserva la leyenda de procedencia. No se atribuye al mensaje una ejecución nueva ni se deduce evidencia a partir de lo que escribió el modelo.

Ficha e historial del chat comparten el mismo diálogo de intento: carga/error/reintento, función y parámetros originales, resultado y revisión humana sin elección inicial. El enlace comprueba ID, instancia, política, revisión, intento y estado antes de mostrar el contenido. Una instancia reutilizada o referencia incompatible no permite revisar otro encargo. Consultar y comprobar nunca ejecutan ni reanudan. Mantiene comprobación separada del diario MCP cuando corresponde, sin afirmar una resolución conjunta.

La configuración añade únicamente el consentimiento de resultados dentro del formulario existente. La barra lateral y el estilo general permanecen iguales. VoiceOver, entrada física y material nativo siguen siendo comprobaciones separadas de widgets/capturas.

## Evidencia y pendientes

Los tests cubren opt in, destino obsoleto, resultado/outbox atómicos, ACK perdido, receptor no disponible, recuperación de archivo, recepción idempotente, origen/época, rollback de mensaje/recibo, salida inválida/interrumpida y cierre. La prueba de composición usa una respuesta preparada ficticia para recorrer outbox→inbox→worker→Presence con Plugins apagado, sin modelos ni efectos; conserva selección y no duplica al reabrir. Los widgets prueban consentimiento, referencia exacta, errores recuperables y conservación de elección.

Evidencia visual, sonda FRB, compilación y cifras finales en testing y el plan. No equivalen a comprensión semántica general, una operación externa real ni interacción física/VoiceOver. La sonda de transporte/contador de D-031 conserva su alcance propio.

La incorporación de estos mensajes al contexto principal continúa en [D-033](provider-context.md), antes de la siguiente entrada explícita y con recibos persistidos.

D-034 incorpora selección contextual consentida por política y retirada local. Pendientes: evidencia/procedencia ampliada de plugins y auditoría de todas las rutas, evaluación empírica y copia histórica. No declarar completado el goal por el canal de entrega local.

El mensaje de una ejecución satisfactoria entrega el informe solicitado cuando la observación contiene sus datos; una confirmación breve de estado no sustituye ese informe. La regresión conserva el décimo registro después de superar 8.000 caracteres y entrega diez resúmenes por encima del antiguo límite de 1.200 sin volver a ejecutar la función. Los límites siguen siendo finitos y el truncamiento/omisión se mantienen explícitos.

### Prueba real desde la TUI — 6 de diciembre de 2026

Se activaron dos ocurrencias acotadas para las 21:29 y 21:36 de Bogotá mediante el editor de Encargos. Ambas despacharon la función publicada y entregaron diez conversaciones de la bandeja de LinkedIn al chat de origen. El resultado estructurado ocupó 6.885 caracteres, sin omisión ni truncamiento. La primera redacción ocupó 1.144 caracteres; la segunda, con el nuevo contrato, 1.527. Editar método/horario conservó el plugin verificado sin delegar otra construcción. Esta prueba usa un temporizador cercano real, no adelanta el reloj ni acredita una entrega observada a las 08:00. Se retiraron las configuraciones temporales al limpiar los catálogos de la campaña; los recibos se conservan en .verification/autonomy-followup/results.json.


La campaña de Gmail añadió una ejecución real de `read_flow`: la ocurrencia del 7 de diciembre de 2026 a las 05:01 UTC recuperó diez conversaciones y persistió 24.767 caracteres sin omisión. La primera entrega falló porque presence aún limitaba el texto a 1.600 caracteres pese a que la redacción aceptaba 6.000. Se comparte ahora el límite mediante `gennie_llm::notices::MAX_REPORT_CHARACTERS`; al reabrir, el aviso listo de 2.434 caracteres se entregó sin otra consulta web ni inferencia. La regresión local cubre 6.000 caracteres Unicode, rechazo de 6.001 e idempotencia del recibo. La ocurrencia cercana y su recuperación no acreditan observar un envío a las 08:00.


Una ocurrencia nueva de Promociones, el 7 de diciembre de 2026 a las 05:33 UTC, verificó después el recorrido sin recuperación ni reapertura: una llamada a la composición recuperó diez conversaciones, persistió 24.632 caracteres sin omisión y el bot entregó automáticamente un informe de 2.731 caracteres, con agrupación 3+4+3 y límites de imágenes/adjuntos explícitos. Se configuró mediante la TUI sin iniciar otra construcción. Los temporizadores cercanos verifican ejecución y entrega real, no observación de las horas diarias originales. Al cerrar la campaña se retiran plugins y encargos de prueba; el historial de intentos se conserva.


Los informes periódicos de seguimiento se redactan a partir del período, la fuente, los recuentos y hasta doce referencias. El asistente recibe solo esa selección para estos informes. Las urgencias y los resultados de acciones también pasan por la redacción de avisos locales con su permiso vigente. Si falla el turno, Gennie conserva una alternativa breve para esos avisos informativos y para el informe. Las preguntas y decisiones contextuales mantienen su autorización y validación propias.
