# Proactividad bajo demanda

2026-10-26. `apps/proactivity` proporciona un cliente bloqueante de decisiones bajo demanda, con `typesafe/jev-1.14` y `openai/gpt-6-luna-decisions` seleccionados en la instancia de guía persistida (D-029). Ambos usan `https://openrouter.ai/api/alpha/decisions`; el cliente limita preguntas y tamaños, tiempo de espera y redirecciones, y no registra contenido, respuestas ni credenciales. La respuesta se entrega estructurada al consumidor; no decide acciones ni inventa umbrales.

Bootstrap inyecta la clave opcional `GENNIE_OPENROUTER_API_KEY` por `Secrets`, sin incorporarla a `Config`, `AppState` o SQLite. No se escribe ni configura una clave por cuenta del usuario. La ausencia de clave no impide el arranque; una clasificación expresa el error al intentarse. No se crean observadores, scheduler, consulta de encargos ni llamadas de red al iniciar. D-030 conecta propuestas seleccionadas y D-034 preparación periódica expresamente autorizada. Proactivity no tiene scheduler propio: el consumidor entrega cada observación consentida y reserva antes de consultar; no se habilitan rutinas por guardar perfiles.

Fuentes: [OpenRouter Jev](https://openrouter.ai/blog/insights/what-is-jev/) y [OpenRouter GPT-6 Luna Decisions](https://openrouter.ai/openai/gpt-6-luna-decisions/). La prueba de contrato local no demuestra acceso a la cuenta, disponibilidad del proveedor ni calidad de decisión.

Desde D-029 bootstrap inyecta GuideSettings mediante un callback propio del cliente. La guía nace deshabilitada; evaluate relee habilitación/modelo/personalización y compone preguntas con la regla fija de propuesta al bot, sin ampliar autoridad. No admite herramientas o parámetros de razonamiento. Configurar desde Arquitectos no inicia una petición. D-030 inyecta evaluate al flujo de borradores del bot: selección humana, reserva previa, valoración única y revisión humana. El consejo vuelve al bot y no aplica propuestas. La prueba HTTP local recorre esta configuración; no demuestra inferencia real.

D-034 incorpora PreparedEvaluation: configura modelo/revisión/personalización sin red, revalida perfil/módulo y consume esa preparación en una evaluación. Bootstrap adapta el permiso de política y la consulta al worker del bot; no añade import entre apps. La guía devuelve probabilidades al bot, sin umbral universal ni comunicación directa. Los recibos/datos de decisión pertenecen a LLM, con recuperación sin repetir la misma consulta. Ver [valoración contextual](contextual-notices.md).

## Contrato de elección para Encargos

`prepare_monitoring_decision` captura sin red la revisión, el proveedor, el modelo y las instrucciones del Guía. Comprueba la configuración de nuevo justo antes de consultar. OpenAI usa `POST /v1/decisions` con `gpt-6-luna`, `input`, una pregunta `choice` y opciones con valor y descripción. OpenRouter usa `POST /api/alpha/decisions` con el modelo elegido, `state` y los criterios indexados por opción. El cliente comparte el transporte acotado con las valoraciones anteriores y envía una sola solicitud. [OpenAI Decisions](https://developers.openai.com/api/reference/resources/decisions/methods/create) · [OpenRouter Decisions](https://openrouter.ai/docs/guides/features/decisions)

La respuesta identifica la pregunta y la elección debe pertenecer al catálogo enviado. El contrato distingue respuesta inválida, negativa del modelo, rechazo HTTP, límite de frecuencia, cuota agotada y resultado sin confirmar. La ausencia de uso reportado se representa como dato ausente. El recibo contiene proveedor, modelo solicitado, modelo reportado si está disponible, estado, tokens y coste cuando el proveedor los devuelve. Encargos puede conservarlo junto al estado de su trabajo de valoración y proyectarlo en Actividad.

Bootstrap inyecta `OPENAI_API_KEY` para la ruta directa y `GENNIE_OPENROUTER_API_KEY` para OpenRouter desde `Secrets`. El perfil Guía de Empleados define el proveedor, el modelo y las instrucciones de la revisión que se usa al preparar cada consulta. OpenRouter admite los modelos Jev y GPT-6 Luna Decisions del catálogo del Guía. OpenAI directo usa `gpt-6-luna`. Los borradores y avisos contextuales usan el mismo perfil. Si está seleccionado OpenAI directo, sus valoraciones de probabilidad se envían como preguntas `predicate` y el adaptador devuelve las probabilidades en el formato esperado por esos consumidores. [Referencia de OpenAI Decisions](https://developers.openai.com/api/reference/resources/decisions/methods/create)

El cierre de Encargos comprobó decisiones y consumo real con Jev. La consulta directa de OpenAI Decisions con la clave configurada recibió HTTP 401, igual que la consulta de su catálogo de modelos. Una respuesta rechazada queda registrada como resultado del proveedor elegido. [Evidencia por adaptador](../plans/proactividad-encargos.md#g2--2026-12-09--evidencia-de-adaptadores)

## Decisiones sobre novedades

El worker de Encargos consulta al Guía cuando una lectura comparable confirma una novedad semántica, el usuario autorizó el proveedor y los campos necesarios y hay más de una salida aplicable. El plan limita el catálogo y aporta el criterio. El Guía recibe solo los campos autorizados de aquella entrada. Una novedad sin Guía o con valoración fallida queda consultable en Actividad.

Guardar cierra la evaluación. Avisar registra los hechos para redactar un mensaje en el chat autorizado en la misma transacción. Escalar conserva un trabajo de entrega local con una clave por novedad. Después de la elección positiva, el Asistente reserva un turno para redactar la intervención aprobada o el resumen del grupo. [Entrega y recuperación](assignment-notices.md#escalamiento-de-una-novedad) · [Plan y pruebas](../plans/proactividad-encargos.md#historial-de-avance)

## Autorización y retirada por encargo

Cada plan autoriza los campos en `share_with_guide`. El perfil Guía determina el proveedor y modelo de la consulta. El valor histórico de `guide_provider` se conserva como un límite de consentimiento del encargo. Si difiere del proveedor del Guía, Encargos conserva la novedad sin enviar los campos. La persona puede actualizar el permiso en la ficha del encargo con **Usar el proveedor del Guía**. Una credencial ausente deja la valoración sin proveedor disponible.

Se revalidan la revisión vigente, el permiso y el origen antes de enviar al Guía y al incorporar el escalamiento al buzón del bot. La entrega local vuelve a comprobar el origen y la política antes de publicar el mensaje. Una respuesta perdida después del envío queda incierta. El worker guarda esa evaluación y continúa con las siguientes novedades sin volver a consultar la misma.

La retirada del permiso guarda una revisión sin proveedor ni campos compartidos, cancela las evaluaciones pendientes y conserva el calendario, la referencia de lectura y los vencimientos locales. Una lectura que ya estaba en curso bajo la revisión anterior puede quedar descartada al confirmar. Si se elimina el chat, las valoraciones y entregas asociadas pierden su destino. La lectura autorizada de la fuente sigue programada. [Evidencia](../plans/proactividad-encargos.md#historial-de-avance)

## Presupuestos de inferencia en Encargos

`monitoring.inference_budget.guide_per_day` admite entre 0 y 1000 y tiene un valor predeterminado de 30. El contador pertenece a la instancia del encargo y se reinicia en el día UTC. La redacción se reserva una vez por intervención aprobada o por resumen agrupado. El plan puede fijar un cupo diario de redacción entre 0 y 1000 con `llm_per_day`. Omitirlo o guardarlo como `null` deja la redacción ligada a la intervención aprobada.

La reserva precede a la salida hacia el proveedor. El límite del Guía se aplica antes de enviar la novedad. Cada intervención aprobada y cada [aviso contextual autorizado](assignment-notices.md#plantillas-locales-de-seguimiento) reserva como máximo un turno y consume el mismo cupo de redacción si el plan lo fija. Los hechos comprobados por las reglas locales pueden redactarse sin consultar al Guía. Un intento incierto conserva su reserva. Los vencimientos, las lecturas y el registro de novedades siguen cuando se agota un contador.

En Actividad, el detalle de una ejecución reúne lecturas iniciadas, intentos reservados, decisiones confirmadas, omisiones y escalamientos pendientes o sin confirmar. El Guía aporta el uso de su respuesta. Codex aporta el último uso notificado para el turno aislado. El dato queda ausente si el proveedor no lo informó durante el turno. Una reserva describe un intento local y puede preceder a una interrupción de transporte. [Comprobaciones](../plans/proactividad-encargos.md#d4--2026-12-09)

## Seguimiento en Chats

El panel flotante consulta el diario de Encargos mientras permanece abierto. Muestra revisiones recientes, hallazgos locales, vencimientos y valoraciones del Guía. La reserva registra el proveedor y el modelo de la consulta. El panel toma el criterio de la versión del plan que se ejecutó y el resultado del recibo de valoración.

También aparecen las preparaciones recurrentes guardadas con el contrato anterior `follow_up`. Para estas revisiones, el coordinador consulta el recibo contextual de LLM y muestra el estado de valoración o la acción del Asistente. La clasificación conserva la atribución del Guía cuando se reservó su consulta. La vista proyecta códigos de estado y acción, y el nombre del modelo si está registrado.

Durante una consulta en curso, la vista local puede mostrar fragmentos de hasta cuatro campos del contexto autorizado. La confirmación, la recuperación tras un cierre y la retirada del permiso eliminan ese contexto de la cola. El panel usa el diario existente y las consultas del dashboard.

La sonda `node scripts/probes/dashboard_web.mjs` comprobó en Chromium la transición de lectura en curso a consulta de Jev y decisión de avisar con plantilla. Alimentó el diario con un encargo sintético y leyó la ruta HTTP real. Verificó que la vista cabe a 320 píxeles, que el extracto se retira al resolver la consulta y que el seguimiento queda fuera del historial. La prueba Rust de Encargos verificó la reserva y la proyección de un rechazo por cuota con los campos autorizados. Ambas comprobaciones se ejecutaron sin contactar al proveedor.

La sonda también verificó que un seguimiento anterior aparece mientras lee la fuente y después muestra la decisión de registrar sin aviso. El recibo de prueba pasó por la ruta HTTP real con datos sintéticos.

## Consumo y coste en el panel

El total abarca los intentos de consulta registrados en todo el historial de proactividad de Encargos. Incluye las valoraciones del Guía, los turnos contextuales del Asistente y los escalamientos de novedades. Estos últimos se cuentan desde el diario de Encargos. Las lecturas locales, las plantillas y las omisiones por presupuesto quedan fuera del recuento de consultas. Una reserva sin recibo puede sumar una consulta con datos pendientes.

El panel da prioridad al coste reportado. Si falta y los tokens permiten aplicar una tarifa estándar conocida de Decisions, conserva una estimación en el recibo de la consulta. Las estimaciones usan las tarifas verificadas el 9 de diciembre de 2026 para OpenAI directo, Jev 1.14 y GPT-6 Luna Decisions de OpenRouter. Se expresan en USD y distinguen la caché cuando la tarifa aplicable está documentada. [OpenAI Decisions](https://developers.openai.com/api/docs/guides/decisions#pricing-and-availability) · [Caché de GPT-6 Luna](https://developers.openai.com/api/docs/models/gpt-6-luna) · [Jev 1.14](https://openrouter.ai/typesafe/jev-1.14) · [GPT-6 Luna Decisions en OpenRouter](https://openrouter.ai/openai/gpt-6-luna-decisions)

LLM guarda los tokens que recibe del turno aislado cuando confirma su recibo de valoración. En el panel, **Total spent** suma en USD los importes disponibles de los dos diarios locales. La suma vale cero cuando todavía no hay ningún importe registrado. Abrir el panel no consulta precios, genera inferencias ni solicita datos de facturación a los proveedores.

Pasaron 152 pruebas focalizadas de Rust, Clippy y la sonda de Chromium. La sonda comprobó el desglose por consulta y un total que incorpora un recibo fuera de la lista visible. La prueba de migración con SQLite temporal conservó el recibo histórico sin medición.
