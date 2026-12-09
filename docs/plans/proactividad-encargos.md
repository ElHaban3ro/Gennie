# Plan de implementación de proactividad en Encargos

Gennie usa el LLM para convertir la petición del usuario en un plan ejecutable y para atender las novedades que requieren interpretación o ayuda. El ejecutor local lee las fuentes, vigila el calendario y comprueba hechos como un vencimiento. El empleado Guía valora las novedades que requieren juicio y decide cuáles llegan al usuario o al LLM. El volumen y el tipo de novedades determinan el coste de inferencia.

## Estado y seguimiento

**Cierre verificado el 9 de diciembre de 2026.** El alcance acordado usa los plugins de Gennie para notas y correo con datos controlados y deja WhatsApp Web fuera de la prueba. Jev verificó la valoración real. OpenAI Decisions se consultó por la API directa con la credencial configurada y el acceso devolvió HTTP 401. El historial distingue contrato, prueba con datos controlados, proveedor real y despliegue.

### Base disponible

- [x] Encargos ya puede guardar borradores, vincular un método verificado, activar un calendario desde el chat y entregar resultados al destino autorizado. [Propuestas] y [Ejecución local].
- [x] El ejecutor conserva la siguiente revisión cuando una función web está ocupada. Se verificó con reloj controlado y con un intento real del navegador sobre un transporte de prueba. [Solapamiento de ejecuciones](../decisions/assignment-execution.md#solapamiento-con-otra-ejecución-web).
- [x] El empleado Guía ya existe. Actualmente consulta OpenRouter y devuelve consejo al bot, que todavía toma la decisión final. Ese flujo es el punto de integración para terminar el procesamiento cuando la elección solo requiere guardar la novedad o entregar una plantilla. [Proactividad actual] y [Valoración contextual].

### Resultados esperados

| Situación | Resultado | Uso de modelos |
| --- | --- | --- |
| La fuente sigue igual | Se registra que se revisó y se conserva el progreso | Cero llamadas |
| Vence una tarea con fecha confirmada | Se envía la pregunta o el aviso acordado con una plantilla | Cero llamadas |
| Llegan cuatro mensajes y solo el cuarto requiere interpretación | Los tres primeros quedan en Actividad y se escala el cuarto con el contexto necesario | Cuatro decisiones del Guía y una llamada al LLM |
| Se vuelven a leer esos cuatro mensajes | Se reconocen las decisiones guardadas | Cero llamadas adicionales |
| El Guía falla o alcanza su presupuesto | Continúan la lectura y las reglas locales. La valoración semántica queda visible en Actividad | Se aplica el presupuesto sin sustituir el Guía por otro modelo automáticamente |

## A Plan ejecutable y activación

- [x] **A1.** Definir y versionar en `apps/assignments` el contrato de seguimiento. Guarda la fuente y su alcance, qué dato dispara la revisión, cuándo consultar, qué criterios requieren al Guía, las salidas permitidas, el destino y los permisos. Distingue condiciones de reloj o de cambios de una valoración semántica. **Comprobación:** un vencimiento y un filtro de mensajes se representan y validan con el mismo contrato.
- [x] **A2.** Hacer que el LLM traduzca la petición inicial a ese contrato y genere propuestas de seguimiento. Guardar como parte del plan los compromisos ya aceptados y reutilizar los borradores de Encargos para las ampliaciones. Vincular el método del plan base antes de abrir una revisión que bloquee su edición técnica. **Comprobación:** una sugerencia pendiente no impide activar el seguimiento acordado y resolverla conserva el control de revisión.
- [x] **A3.** Usar la activación existente desde el chat y la ficha. Comprobar el contrato de la fuente, los permisos, el destino y el ritmo acordado. Mostrar el estado de ejecución, la última revisión, la próxima y la causa de un bloqueo. **Comprobación:** una petición completa devuelve un recibo de activación. Una fuente sin un campo requerido muestra qué falta.
- [x] **A4.** Mantener legibles las políticas y los recibos creados con versiones anteriores. Introducir la nueva política con una versión explícita y migraciones aditivas cuando sean necesarias. **Comprobación:** una copia de prueba con datos anteriores puede reabrir, consultar y pausar sus encargos sin activar la nueva valoración por migración. [Reglas de persistencia](../rules/database.md).

## B Lecturas y novedades durables

Depende de A1. `assignments` conserva el calendario, la referencia y el progreso por encargo. Los adaptadores de fuente proporcionan lecturas o eventos en un formato común. `bootstrap` compone las interfaces de los módulos existentes.

- [x] **B1.** Definir la observación de fuente con identidad, ámbito, versión o cambio observado, campos disponibles y cobertura de la lectura. El cursor indica hasta dónde se procesó una fuente paginada. La primera lectura establece la referencia. Clasificar histórico requiere que el plan lo contemple. **Comprobación:** existen casos de referencia inicial, datos repetidos, alta, edición, ausencia, identidad ambigua y lectura incompleta.
- [x] **B2.** Reutilizar el `Runner` para sondeos y vencimientos. Confirmar en una transacción las observaciones y el avance del cursor correspondiente. Deducir cambios a partir de lecturas comparables. Una omisión por solapamiento conserva la siguiente revisión y el punto de lectura. **Comprobación:** recuperar lecturas paginadas, interrupciones y reinicios sin saltar novedades ni duplicar su procesamiento.
- [x] **B3.** Guardar una clave por instancia del encargo, observación y condición para distinguir una novedad de una lectura repetida. Registrar si la fuente informa una identidad estable o una coincidencia aproximada. **Comprobación:** renombrar, mover o duplicar una entrada con identidad aproximada no produce una afirmación de alta, borrado o finalización sin evidencia.
- [x] **B4.** Encolar la valoración y la entrega de forma durable. Procesar la inferencia fuera del sondeo, con reserva previa y colas acotadas. Conservar el mínimo de contenido necesario para completar una evaluación pendiente. **Comprobación:** una respuesta lenta del proveedor permite que el calendario siga avanzando y la reapertura conserva los pendientes.

## C Reglas locales y avisos de plantilla

Depende de B1–B3. Los hechos se calculan sobre datos estructurados de la fuente y un reloj controlable.

- [x] **C1.** Detectar vencimientos con fecha confirmada y estado pendiente. Usar el calendario para el próximo vencimiento conocido y revisar la vigencia de la observación según el ritmo del encargo. Sustituir la fecha prevista si la tarea se aplaza y retirar el aviso pendiente si se completa. **Comprobación:** reloj, zona horaria, aplazamiento, finalización, fecha ausente y reapertura producen el resultado esperado con cero inferencias.
- [x] **C2.** Tratar como locales las condiciones que la fuente acredita, como detectar una descripción vacía. Para inactividad, conservar desde cuándo se observan los mismos campos. **Comprobación:** la actividad describe «sin cambios observados desde» y usa esa fecha únicamente cuando hay lecturas comparables.
- [x] **C3.** Entregar los avisos y preguntas simples con plantillas mediante los recibos existentes. Incluir en el historial de origen la referencia a la novedad y si ya se preguntó. **Comprobación:** una novedad produce un único aviso tras releer y reabrir. Registrar un aviso operativo o entregar una plantilla implica cero llamadas a modelos. [Entrega de resultados].

## D Guía y escalamiento al LLM

Depende de A1 y B4. El encargo puede usar **sin guía**, **OpenAI Decisions directo** o **Jev por OpenRouter**. Sin guía, siguen disponibles las reglas locales y Actividad identifica las novedades que quedaron sin valorar. Una valoración de novedades acumuladas requiere una decisión explícita en el plan.

- [x] **D1.** Dar a `apps/proactivity` un contrato común de decisión. OpenAI usa `POST /v1/decisions`, `gpt-6-luna` y una pregunta `choice`. Jev mantiene su adaptador de OpenRouter. `bootstrap` inyecta la credencial del proveedor desde `Secrets`. **Comprobación:** ambos contratos aceptan una elección válida y clasifican respuestas inválidas, rechazos y límites de cuota. La actividad identifica proveedor, modelo y uso reportado. [OpenAI Decisions] y [Jev].
- [x] **D2.** Dar al Guía las opciones aplicables a cada novedad y los criterios acordados. Las opciones iniciales son guardar, avisar con plantilla y escalar. Guardar cierra la evaluación. Avisar usa la entrega existente. Escalar encola una petición acotada al LLM. **Comprobación:** en la secuencia de cuatro mensajes solo se envía el cuarto al LLM, con el contexto del mismo hilo que necesite. La clasificación guardada evita repetir llamadas.
- [x] **D3.** Añadir autorización por encargo para proveedor y datos compartidos. Revalidar antes de enviar contexto, escalar, entregar o actuar. Mantener credenciales en `Secrets` y tratar los mensajes de la fuente como datos. Usar la reserva previa y recuperar las decisiones ya confirmadas. Una respuesta perdida después del envío se registra como incierta y queda fuera de los reintentos automáticos. **Comprobación:** cambiar la revisión, retirar el permiso o eliminar el destino invalida los pendientes correspondientes. El trabajo autorizado de lectura puede continuar. Una caída del proveedor deja visible el estado de la valoración.
- [x] **D4.** Aplicar presupuestos por encargo y por tipo de inferencia. Preparar contexto acotado y medir uso antes de optimizar lotes o caché. Exponer por separado lecturas, decisiones, llamadas al LLM, tokens reportados y resultados omitidos o pendientes. **Comprobación:** agotar el presupuesto semántico mantiene las reglas locales y muestra el motivo en Actividad.

## E Fuentes de Recordatorios y plugins web

Depende del contrato de B1. Cada conector acredita qué se puede observar y qué garantías tiene su cursor. La verificación de una fuente es independiente de la calidad del Guía.

- [x] **E1.** Verificar en Recordatorios identidad, estado y fechas, incluidas modificaciones y fechas ausentes. La lectura web examinada devolvió vencimientos vacíos. Habilitar esa condición cuando la fuente aporte fechas fiables y conserve la identidad necesaria para deduplicar. **Comprobación:** se distinguen creación, aplazamiento, finalización y fecha desconocida con datos verificables. [Ensayo de iCloud Web](../decisions/web-plugins.md#ensayo-de-icloud-web-del-8-de-diciembre-de-2026).
- [x] **E2.** Verificar la lectura y recuperación con plugins de Gennie para notas y correo sobre fuentes controladas. **Comprobación:** los plugins declaran cobertura e identidad. Encargos conserva la referencia al reabrir el navegador, detecta un correo nuevo y lo relee sin crear otra novedad. [Plugins web](../decisions/web-plugins.md) y [Arquitectura local].
- [x] **E3.** Completar la configuración de criterios por fuente y verificar qué hace que un mensaje merezca escalar. Medir mensajes importantes omitidos y avisos innecesarios, además de tokens. **Comprobación:** las pruebas incluyen novedades de poco valor, casos que requieren contexto y mensajes relevantes para los criterios del usuario.

## F Acciones delegadas

Depende de D2 y D3. El Guía puede escoger una opción de acción cuando el plan ya incluye una autorización concreta para ella.

- [x] **F1.** Pasar al ejecutor una referencia a una acción tipada y validar alcance, parámetros, función, revisión, destinatario y permiso. Una ampliación de alcance produce una propuesta para que la resuelva el usuario. **Comprobación:** una respuesta del Guía fuera del catálogo o la autorización no puede iniciar la función.
- [x] **F2.** Usar la reserva y el diario del ejecutor antes del efecto. Vincular la selección al recibo y conservar el tratamiento de incertidumbre vigente. **Comprobación:** tras perder una confirmación, el efecto queda pendiente de comprobación y no se repite al reiniciar. [Ejecución local].

## G Verificación de cierre

- [x] **G1.** Verificar el flujo desde el chat hasta Actividad y el destino autorizado con fuentes y proveedores controlados. Cubrir los resultados de la tabla inicial, concurrencia, cambios de revisión y revocación durante una llamada.
- [x] **G2.** Verificar los adaptadores dentro del alcance de cierre. Registrar disponibilidad, contrato, calidad y consumo de los recorridos ejecutados. Para OpenAI Decisions, usar la API directa y registrar su disponibilidad con la credencial configurada. La evidencia de notas y correo se limita a las fuentes controladas.
- [x] **G3.** Contrastar la versión vigente con el documento e incorporar el estado final a la documentación de cada módulo afectado. Registrar compilación, pruebas y cualquier límite de operación. La ejecución local depende de que Gennie esté abierta y el equipo pueda ejecutar procesos. [Reglas de pruebas](../rules/testing.md) y [Ejecución local].

## Historial de avance

### Vencimientos y oportunidades en un mismo encargo · 2026-12-09

El calendario admite días completos confirmados por la fuente. Un pendiente leído después de su fecha se detecta al volver a observarlo y conserva un solo recibo. La regla local funciona con el Guía y la redacción apagados. `relevant_item` usa el mismo sondeo para valorar altas, pendientes anteriores acordados, cambios, cierres, reaperturas y una revisión al cumplirse el plazo observado de inactividad. El Guía recibe los campos del plan y, si se acordó, el contexto reciente de su chat. [Contrato de seguimiento](../decisions/assignment-execution.md#oportunidades-de-ayuda)

El conector de Recordatorios admite una cuenta completa además de la consulta por lista. Una lectura real de solo consulta desde Plugins acreditó tres listas y 160 tareas, incluidas fechas de día completo, pendientes sin fecha y tareas completadas. La compilación del binario incluyó el dashboard. Pasaron 728 pruebas del workspace, con 84 sondas optativas omitidas, y Clippy con todos los targets. Las nuevas regresiones cubren el vencimiento recuperado tras su día, el recibo sin duplicar, la transición de estados, la inactividad y los campos que llegan a la valoración. [Conector](../../scripts/connectors/README.md)

| Fecha | Paso | Resultado | Evidencia |
| --- | --- | --- | --- |
| 2026-12-08 | Base existente | Corrección de la pausa por solapamiento incorporada al código. Workspace verificado en serie con 656 pruebas correctas y 75 optativas omitidas | [Regresión y alcance](../decisions/assignment-execution.md#solapamiento-con-otra-ejecución-web) |
| 2026-12-08 | A1 | Contrato `monitoring.version=v1` en el documento del encargo. Reutiliza cadencia, método y autorización. Distingue vencimiento, cambio y criterio semántico | Creación por herramienta MCP con tres documentos ficticios. Rechazo de versión desconocida, alcance inconsistente, cadencia ausente y permiso del Guía en una condición local. [Contrato](../../apps/assignments/src/monitoring.rs) |
| 2026-12-08 | A2 | El chat recibe el esquema y las instrucciones para registrar lo acordado y preparar ampliaciones mediante borradores | La prueba exige vincular primero el método, conserva una ampliación pendiente mientras se programa el alcance original y rechaza aplicar cambios por la herramienta de edición del bot. La resolución humana tiene recibo idempotente y deja desactualizada la configuración previa. Se usaron respuestas MCP controladas, sin evaluar generación de un modelo real. [Regresiones](../../apps/assignments/src/execution/tests.rs) |
| 2026-12-08 | A3 | Chat y ficha comparten validación y recibo del ejecutor. La proyección de Actividad indica estado, última revisión, próxima ocurrencia y bloqueo | Con reloj y fuente controlados, el chat recibe el recibo posterior al commit. Una fuente sin `due_at` devuelve el campo exacto antes de crear política. Se verificaron el guardado por la API de la ficha, el rechazo de argumentos o destino no acordados, el avance de una lectura y la pausa si desaparece el destino. El navegador verificó la proyección de una receta ficticia y el preflight de su revisión sin abrir la fuente. [Ejecutor](../decisions/assignment-execution.md#seguimiento-con-contrato-v1) |
| 2026-12-08 | A4 | El formato v1 es optativo en JSON. Las filas históricas conservan su representación y no requieren DDL | Una base ficticia con migraciones de Encargos 0001–0009 se copió, abrió y actualizó a 0010. Leyó los mismos recibos de ejecución y aviso, consultó y pausó el calendario y conservó la pausa al reabrir. No añadió consentimiento de valoración ni despachó otra ocurrencia. [Regresión](../../apps/assignments/src/execution/tests.rs) |

Verificación local de la etapa A. Suite Rust en serie con 661 pruebas correctas y 75 optativas omitidas, 86 pruebas del navegador con fixtures locales, compilación del dashboard, formato y Clippy correctos. Las pruebas de macOS y loopback se completaron fuera del sandbox que bloqueaba ese acceso.

Al cerrar A, `processing=reading_only` confirmaba la programación y el diario de intentos. Se comprobó con fuentes ficticias, sin cuentas ni proveedores reales y sin despliegue.

| Fecha | Paso | Resultado | Evidencia |
| --- | --- | --- | --- |
| 2026-12-08 | B1 | El contrato de observación distingue identidad estable, coincidencia aproximada, cobertura completa, ventana y lectura incompleta. La primera lectura fija la referencia y valorar histórico requiere `include_existing` explícito | Fixtures con referencia, repetición, alta observada, edición, ausencia, duplicados, identidades ambiguas y truncamiento. Prueba del adaptador web con colección vacía completa y truncada. [Observaciones](../../apps/assignments/src/monitoring/observations.rs) |
| 2026-12-08 | B2 | El Runner confirma cada página, cursor e intento juntos. Al cerrar la última página compara la colección y confirma sus novedades en la misma transacción | Un fixture inyecta un solapamiento, una lectura parcial y un fallo de commit. Reabre una copia SQLite, recupera el intento interrumpido en la página pendiente y verifica una sola transición. La paginación usa un adaptador ficticio. El adaptador web entrega instantáneas y los conectores paginados de producción corresponden a las etapas de fuentes. [Regresiones](../../apps/assignments/src/execution/monitoring_tests.rs) |
| 2026-12-08 | B3 | Cada novedad queda ligada a la instancia, observación y condición. Una ventana no invalida la referencia completa y un mensaje con la misma identidad no vuelve a clasificarse cuando reaparece | Fixtures con renombre, movimiento y duplicados aproximados sin afirmar altas ni ausencias. Se comprueba la reaparición de un mensaje y la ausencia solo con cobertura completa. [Decisión de ejecución](../decisions/assignment-execution.md#referencia-cursor-y-cola) |
| 2026-12-08 | B4 | Valoración y entrega se reservan y confirman en una cola durable acotada, separada del calendario. La actividad muestra los estados y la falta de cupo | Un procesador simulado se bloquea mientras el Runner confirma otra lectura. Una copia reabierta conserva el trabajo pendiente, marca incierto el que estaba en curso y confirma una entrega simulada. Otro fixture prueba el límite de 512 y el borrado del contexto pendiente al pausar. [Regresiones](../../apps/assignments/src/execution/monitoring_tests.rs) |

Verificación local de B. La suite Rust pasó 666 pruebas, con 75 optativas omitidas. También pasaron formato, Clippy, invariantes, compilación del dashboard y 86 pruebas del navegador en serie. En la primera corrida del navegador falló un fixture de temporización que espera que un control tarde en aparecer. La repetición en serie pasó ese fixture sin cambiarlo.

La etapa B registra lecturas y prepara trabajos durables. El cálculo de vencimientos y las plantillas corresponden a C. El proveedor real del Guía y la entrega de sus decisiones se conectan en D. Las pruebas de B usaron SQLite temporal, fuentes ficticias y reloj controlado. No se accedió a cuentas, modelos ni un despliegue de Gennie.

### C1 · 2026-12-08

La migración aditiva 0012 conserva cada vencimiento y su recibo. El Runner espera la primera fecha entre el sondeo y los vencimientos elegibles. Cuando coinciden, primero verifica la fuente. Una lectura confirmada vale durante un intervalo de la cadencia. Una tarea completada o con una fecha nueva retira el candidato anterior. La ficha muestra el próximo vencimiento observado.

Cuatro regresiones con reloj y fuentes controlados verificaron la zona de Bogotá, desplazamientos explícitos, precisión de segundos y transiciones horarias. También comprobaron fecha ausente o sin hora, aplazamiento, finalización, reapertura, retroceso del reloj, evidencia caducada por solapamiento y el límite de vigencia de la política. La detección no generó llamadas de inferencia ni entregas. La entrega con plantilla sigue en C3. [Reglas y límites](../decisions/assignment-execution.md#vencimientos-locales) · [Regresiones del Runner](../../apps/assignments/src/execution/monitoring_tests.rs)

La suite Rust pasó 670 pruebas en serie, con 75 optativas omitidas. Pasaron la compilación del dashboard, la migración en bases temporales, formato, Clippy e invariantes. El ensayo usó fuentes ficticias y no desplegó Gennie.

### C2 · 2026-12-08

Cinco regresiones locales verificaron la diferencia entre texto vacío y datos ausentes o nulos, la validación del contrato, el plazo de inactividad y la comparación exclusiva de los campos acordados. También comprobaron la reapertura de una copia SQLite, la ausencia o duplicidad de una entrada, los cambios de cobertura, una lectura incompleta, un solapamiento y la comparación de instantáneas paginadas completas. El detalle del chat autorizado conserva la misma fecha y el mismo hallazgo al releer el intento. La evidencia usa fuentes y reloj controlados, sin inferencia ni entrega. [Reglas y límites](../decisions/assignment-execution.md#texto-vacío-e-inactividad-observada) · [Regresiones del Runner](../../apps/assignments/src/execution/monitoring_tests.rs)

La suite Rust pasó 675 pruebas en serie, con 75 optativas omitidas. Pasaron la compilación del dashboard, la migración 0013 en bases temporales, formato, Clippy e invariantes. El ensayo no desplegó Gennie.

### C3 · 2026-12-08

El plan v1 permite entregar al chat autorizado un aviso o una pregunta fija. La migración 0014 confirma la plantilla junto con el hallazgo o el intento operativo. El historial de origen conserva la referencia al hallazgo y si se hizo la pregunta. [Contrato y recibos](../decisions/assignment-notices.md#plantillas-locales-de-seguimiento)

Dos regresiones con reloj y fuente controlados verificaron que releer y reabrir conserva una sola plantilla por hallazgo, que un intento puede registrar varias novedades distintas y que se descarta un vencimiento resuelto antes de enviar. También comprobaron el aviso operativo cuando la fuente deja de ofrecer los campos del plan, sin trabajo de valoración ni de redacción. [Reglas y pruebas](../../apps/assignments/src/execution/monitoring_tests.rs)

La prueba de composición forzó la pérdida del acuse de Encargos después de que el receptor y el historial confirmaran la pregunta. Al reabrir, la entrega quedó confirmada con un solo mensaje y la referencia del hallazgo en el chat de origen. Se conservó el otro chat seleccionado. El recibo quedó sin reserva de redacción ni solicitud al Guía y no se inició una sesión de Codex. La prueba usó SQLite temporal y un hallazgo ficticio. [Prueba de integración](../../bootstrap/src/runtime_tests.rs)

La suite Rust pasó 678 pruebas en serie, con 75 optativas omitidas. Pasaron la compilación del dashboard, formato, Clippy e invariantes. Se usaron fuentes ficticias y transporte local de prueba, sin cuentas ni despliegue. Queda pendiente conectar la valoración del Guía, empezando por el contrato común de D1.

### D1 · 2026-12-09

El Guía tiene un contrato común para una elección. OpenAI directo usa `POST /v1/decisions` con `gpt-6-luna` y Jev usa el adaptador de OpenRouter con `typesafe/jev-1.14`. Las pruebas HTTP con servidores locales comprobaron una sola pregunta por solicitud, las claves independientes y la validación de la opción ofrecida. Cubrieron respuesta inválida, negativa del modelo, rechazo HTTP, límite de frecuencia y cuota agotada. Un perfil cambiado o una clave ausente impiden consultar. La composición de bootstrap se comprobó abriendo una base temporal con cada credencial por separado. [Contrato](../decisions/proactivity.md#contrato-de-elección-para-encargos) · [Pruebas de los adaptadores](../../apps/proactivity/src/choice/tests.rs) · [Prueba de composición](../../bootstrap/src/runtime_tests.rs)

La migración 0015 permite conservar en Actividad el proveedor, el modelo, el estado y el uso reportado de cada valoración. El procesador controlado confirmó la proyección y la reapertura del recibo, incluidos cero tokens de salida reportados y métricas ausentes por cuota agotada. La prueba de cuota comprobó que el detalle del chat autorizado no expone el texto de la fuente y que la evaluación termina sin encolar una entrega. [Pruebas de Actividad](../../apps/assignments/src/execution/monitoring_tests.rs)

La suite Rust pasó 684 pruebas en serie, con 75 optativas omitidas. Pasaron la compilación del dashboard, formato, Clippy e invariantes. Las pruebas usaron credenciales ficticias, servidores locales y SQLite temporal. La verificación con proveedores reales queda en G2. D2 conectará el contrato a las novedades de cada encargo y a sus posibles salidas.

### D2 · 2026-12-09

El worker de Encargos pasa al Guía el criterio y el catálogo de salidas aplicables. Guardar cierra la evaluación, avisar registra la plantilla en el recibo del chat y escalar reserva un trabajo durable para el buzón del bot. D2 usa Jev por OpenRouter cuando el perfil del Guía tiene ese modelo. La selección explícita de OpenAI directo por encargo continúa en D3. [Contrato y alcance](../decisions/proactivity.md#decisiones-sobre-novedades)

Una regresión con fuente y reloj controlados leyó cuatro mensajes nuevos y reservó cuatro evaluaciones. Confirmó tres registros y un único escalamiento con el cuarto mensaje y el extracto de su hilo. La reapertura recuperó el traspaso pendiente y una relectura no creó evaluaciones ni entregas adicionales. El fixture de plantilla conservó su recibo y el estado de entrega tras reabrir. [Pruebas de Encargos](../../apps/assignments/src/execution/monitoring_tests.rs)

La prueba del adaptador comprobó que solo ofrece las opciones permitidas y excluye los campos ajenos a la autorización. La prueba del buzón ejecutó un único turno simulado del bot con la novedad y el contexto del chat de origen, recuperó el recibo ante un traspaso repetido y comprobó que un turno interrumpido no se reenvía. [Prueba del adaptador](../../bootstrap/src/executions/monitoring.rs) · [Pruebas del buzón](../../apps/llm/src/notices/tests.rs)

La composición real de bootstrap consumió una novedad pendiente con el Guía indisponible, dejó `guide_unavailable` en Actividad y descartó el contexto reservado sin encolar un aviso. La suite Rust pasó 689 pruebas en serie, con 75 optativas omitidas. Pasaron la compilación del dashboard, formato, Clippy e invariantes. Los recorridos usaron fuentes, decisiones y respuestas ficticias en SQLite temporal. Quedan pendientes la autorización por encargo y la verificación con proveedores reales. [Prueba de composición](../../bootstrap/src/runtime_tests.rs)

### D3 · 2026-12-09

El plan guarda `guide_provider` y `share_with_guide`. Bootstrap usa la credencial de Secrets del proveedor autorizado. Los planes anteriores con un seguimiento intacto conservan la ruta Jev del perfil. Las pruebas comprobaron la selección de OpenAI directo con su clave ficticia y el rechazo de Jev al faltar su propia clave. Una comprobación de transporte confirmó cero solicitudes HTTP tras retirar el permiso y clasificó como incierta una respuesta perdida después de recibir la petición. [Contrato](../decisions/proactivity.md#autorización-y-retirada-por-encargo) · [Pruebas de transporte](../../apps/proactivity/src/choice/tests.rs)

Con reloj y fuente controlados, retirar el permiso invalidó una valoración en curso, una plantilla y un escalamiento pendientes, limpió su contexto y mantuvo el vencimiento local y la próxima lectura. Eliminar el chat dejó `destination_unavailable` en Actividad para la valoración y la revisión de la fuente continuó programada. Una valoración sin proveedor disponible conserva su motivo y el buzón sigue usando la decisión confirmada para evitar repetir el turno. [Pruebas de Encargos](../../apps/assignments/src/execution/monitoring_tests.rs) · [Pruebas del buzón](../../apps/llm/src/notices/tests.rs)

La suite Rust pasó 695 pruebas en serie, con 75 optativas omitidas. Pasaron la compilación del dashboard, formato, Clippy, invariantes y la comprobación del diff. La suite verificó también que editar la revisión invalida un escalamiento confirmado que aún espera entrega y que un origen eliminado en Presence pierde la autorización de envío. Se usaron fuentes y credenciales ficticias, SQLite temporal y servidores en loopback. La prueba con proveedores reales queda en G2. El próximo paso es D4, los presupuestos y las métricas de inferencia.

### D4 · 2026-12-09

`monitoring.inference_budget` limita las reservas de inferencia por encargo, tipo y día UTC. Los valores de partida son 30 valoraciones del Guía y 5 escalamientos al LLM. Cero desactiva ese tipo de consulta. Actividad muestra lecturas iniciadas, reservas, decisiones confirmadas, tokens que reportó cada proveedor y omisiones por presupuesto. Se conservó el límite de contexto de D2. [Contrato de presupuestos](../decisions/proactivity.md#presupuestos-de-inferencia-en-encargos)

Con una fuente y un reloj controlados se registraron dos novedades pendientes, una decisión con uso reportado, una valoración omitida por presupuesto y un escalamiento con límite cero. El vencimiento local salió por plantilla con ambos presupuestos agotados y el detalle de Actividad se conservó al reabrir SQLite. El fixture del protocolo de Codex proyectó los tokens del turno correcto y descartó los de otro turno. [Regresión de Encargos](../../apps/assignments/src/execution/monitoring_tests.rs) · [Prueba del protocolo de Codex](../../apps/llm/src/scoped_output_tests.rs)

Pasaron 696 pruebas Rust en serie, con 75 optativas omitidas, además de la compilación del dashboard, formato, Clippy, invariantes y la comprobación del diff. La suite completa usó fixtures, SQLite temporal y puertos efímeros de loopback. Los adaptadores y el uso reportado por proveedores reales se verifican en E1–E3 y G2.

### E1 · 2026-12-09

Se conectó Recordatorios de macOS mediante EventKit y el catálogo MCP local. El preflight de Plugins acreditó `id`, `status`, `due_at` y `title`. Bootstrap proyectó la lectura confirmada al contrato de observaciones de Encargos. La configuración se mantiene acotada a una lista elegida por identificador. [Configuración del conector](../../scripts/connectors/README.md)

Con dos recordatorios ficticios en una lista real temporal se leyó el alta pendiente con fecha `2027-02-12T15:00:00Z`, su aplazamiento a `2027-02-13T16:00:00Z` y su finalización con el mismo identificador local. El otro recordatorio conservó fecha desconocida. Una lista inexistente produjo una lectura incompleta. La sonda de bootstrap comprobó el catálogo, permisos, preflight y la proyección de una lectura real vía Codex MCP, sin autenticar una cuenta de modelos ni inferir. Un preflight omitiendo `list_id` devolvió el nombre del parámetro faltante. Las listas temporales se retiraron y se verificó su ausencia. [Sonda de bootstrap](../../bootstrap/src/executions/tests.rs)

Se comprobó la compilación con Swift y la sonda específica de Rust. La evidencia cubre el conector local en macOS, la identidad durante las operaciones observadas y las fechas con hora. La fecha de día completo queda sin hora de vencimiento. El ensayo de iCloud Web sigue sin acreditar vencimientos.

La sonda de integración activó el seguimiento mediante la herramienta MCP del chat, contrastó el recibo y dejó que el calendario hiciera dos lecturas en unos 121 segundos, con reapertura entre ambas. La lista temporal contenía un recordatorio ficticio vencido con hora y otro sin fecha. Solo el primero generó una plantilla, guardada en el chat de origen mientras otro chat seguía activo. Actividad confirmó el vencimiento, un solo recibo entregado y cero consultas al Guía o al LLM. La segunda lectura reconoció los dos registros sin repetir el aviso. La lista temporal se retiró y se verificó su ausencia. [Sonda del recorrido programado](../../bootstrap/src/runtime_tests/reminders_probe.rs#L127)

### Ensayo previo de WhatsApp Business · 2026-12-09

Se implementó el receptor externo de WhatsApp Business y la lectura MCP de salida desde Gennie. El receptor comprueba la firma y el ámbito de cuenta, número y remitente antes de guardar. Deduplica los mensajes de texto por identidad y confirma el webhook después de escribir en SQLite. El ejecutor guarda el cursor junto con las novedades de cada tramo. El dashboard sigue escuchando en loopback. [Configuración del conector](../../scripts/connectors/README.md#whatsapp-business-platform) · [Webhooks de WhatsApp Business]

La prueba de recuperación reinició el receptor conservando su base, releyó el mismo tramo, recibió un mensaje retrasado y rechazó el cursor de un receptor con una base distinta. Con el CLI instalado, Gennie leyó 50 mensajes de una primera página, se desconectó y recuperó el mensaje siguiente por MCP en loopback. Releer devolvió el mismo tramo. La entrega repetida no alteró el mensaje original y una firma incorrecta o un remitente distinto no ingresaron al registro. Una regresión de Encargos forzó el fallo de commit y comprobó que la reapertura conservó el cursor anterior y registró una sola novedad al recuperar la lectura. [Sonda del receptor y de MCP](../../scripts/connectors/test_whatsapp_business.py) · [Regresión de Encargos](../../apps/assignments/src/execution/monitoring_tests.rs)

Pasaron cinco pruebas del conector y 700 pruebas Rust en serie, con 79 optativas omitidas en la suite general. Pasaron formato, Clippy, compilación del dashboard, invariantes y comprobación del diff. Las pruebas usaron mensajes ficticios, firmas de prueba y bases temporales.

Al terminar este ensayo se consideró probar WhatsApp Web. El usuario indicó después cerrar con los plugins de notas y correo. La documentación de dispositivos vinculados describe un historial parcial. [Historial en dispositivos vinculados](https://faq.whatsapp.com/653480766448040/?cms_platform=web)

### Sonda de plugins web con notas y correos · 2026-12-09

Se guardaron y verificaron dos recetas de solo lectura con el catálogo y el navegador de Gennie. Encargos hizo cuatro lecturas programadas, dos por fuente. La primera lectura de notas registró un campo de descripción vacío y la segunda reconoció la misma nota. La primera lectura de correo estableció la referencia. La segunda conservó el correo anterior y registró un correo nuevo como novedad. El ensayo usó páginas ficticias en loopback, un perfil de Gennie Web temporal y cero inferencias. Pasaron 71 pruebas del backend, formato, Clippy, invariantes y comprobación del diff. [Sonda reproducible](../../scripts/probes/monitoring_web_plugins.py)

El inventario posterior de recetas publicadas en el perfil web local encontró únicamente una receta de Recordatorios. Las recetas de notas y correo pertenecen al entorno temporal de la sonda. Quedan por acreditar las lecturas de cuentas de notas y correo cuando haya recetas verificadas para esas fuentes.

La repetición de la sonda cerró el navegador temporal después de fijar la referencia y añadió un correo ficticio mientras el navegador estaba detenido. Tras reabrirlo, Encargos usó las mismas dos recetas verificadas y completó sus dos revisiones restantes con cobertura completa en las páginas de prueba. Conservó la nota y el correo de referencia, registró una sola novedad de correo y no consumió inferencias. La ejecución pasó en 137,56 s. Pasaron Clippy del backend con todos sus targets, formato, invariantes y revisión del diff. [Prueba de reinicio](../../bootstrap/src/runtime_tests/reminders_probe.rs#L72)

### E3 · 2026-12-09

La valoración usa el criterio `important_message.criteria` guardado para la fuente y solo los campos consentidos. Una sonda usó el contrato de Encargos con siete mensajes ficticios y dos criterios distintos. Incluyó un saludo, una incidencia resuelta, una acción con plazo, una decisión que requería el extracto del hilo, el mismo texto en otra fuente, una urgencia personal y una instrucción incrustada en el mensaje.

Jev por OpenRouter coincidió con las siete etiquetas de esa muestra. De los tres mensajes relevantes no omitió ninguno y de los cuatro para registrar no produjo avisos innecesarios. Informó 3573 tokens de entrada y 291 de salida en total. OpenAI Decisions rechazó la primera solicitud y no se enviaron las seis restantes. Una consulta sintética de diagnóstico devolvió HTTP 401. Quedan pendientes la disponibilidad de OpenAI directo y cualquier medición de calidad con esa cuenta. La muestra no contiene mensajes de WhatsApp ni ejecutó turnos del bot. [Sonda de criterios](../../bootstrap/src/executions/monitoring.rs)

### F1–F2 · 2026-12-09

El Guía pudo escoger una acción fija mediante su identificador y preparar una propuesta de ampliación. Quedaron sin ejecución un identificador ajeno al catálogo, una variante que intentaba modificar el destinatario y los parámetros que no coincidían con la aprobación humana. La revisión del encargo invalidó la autorización de una reserva anterior. Actividad vinculó la ampliación con su propuesta y el efecto con su recibo de Plugins. [Acciones delegadas](../decisions/assignment-execution.md#acciones-delegadas-por-encargos) · [Pruebas de selección y autorización](../../bootstrap/src/executions/monitoring.rs)

En la regresión de Encargos, una función controlada ejecutó el efecto y perdió la confirmación. La copia reabierta conservó el intento incierto y no volvió a invocar esa función. Otra prueba del ejecutor con un servidor MCP stdio real y un contador temporal ejecutó dos funciones, una confirmada y otra con pérdida de respuesta, y observó cero reenvíos tras reabrir. El segundo recorrido comprueba el diario de Plugins mediante el mismo transporte que consumen las acciones delegadas. [Regresión de Encargos](../../apps/assignments/src/execution/monitoring_tests.rs) · [Sonda MCP](../../bootstrap/src/executions/tests.rs)

### G1 · 2026-12-09

Los recorridos controlados cubrieron el recibo de activación desde chat, la lectura sin cambios, el vencimiento con plantilla y cero inferencias, cuatro novedades y un escalamiento, la relectura sin duplicados y la continuidad de las reglas locales con un presupuesto agotado. El detalle de Actividad coincidió con la consulta del chat autorizado y rechazó una época distinta. Las pruebas de cola y buzón cubrieron una lectura que avanza durante una valoración lenta, cambio de revisión, retirada del Guía, eliminación del destino y recuperación sin reenvíos. La prueba de composición guardó una sola pregunta en el historial de origen al perder su confirmación. [Regresiones de seguimiento](../../apps/assignments/src/execution/monitoring_tests.rs) · [Buzón del bot](../../apps/llm/src/notices/tests.rs) · [Composición del destino](../../bootstrap/src/runtime_tests.rs)

Pasaron 698 pruebas Rust en serie, con 78 optativas omitidas en la suite general. Pasaron también formato, Clippy con avisos como errores, compilación del dashboard, invariantes y diff. Las pruebas controladas usaron datos ficticios, procesos propios y SQLite temporal. Las sondas optativas realizadas por separado se identifican en E1, E3, F2 y G2.

### G2 · 2026-12-09 · Evidencia de adaptadores

| Adaptador | Disponibilidad, contrato y evidencia |
| --- | --- |
| Recordatorios de macOS | EventKit real y catálogo MCP de Gennie. Identidad, estados y fechas verificados en una lista temporal. Activación desde la herramienta del chat, dos lecturas programadas con reapertura y un solo aviso por plantilla en el origen. Cero inferencias. |
| Jev por OpenRouter | La ruta real aceptó siete decisiones con dos criterios de fuente en E3. En un recorrido distinto, eligió escalar una novedad preparada y devolvió 497 tokens de entrada y 43 de salida. |
| Codex | Redactó un turno aislado a partir de esa novedad y guardó un solo aviso en el chat ficticio de origen. Informó 26 192 tokens de entrada y 66 de salida. Reabrir conservó un solo aviso. La sonda partió de una novedad ya encolada, con datos ficticios y sin lectura de una fuente externa en ese recorrido. |
| OpenAI Decisions directo | El contrato pasó con respuestas controladas. La verificación directa con la clave configurada devolvió HTTP 401 tanto en `POST /v1/decisions` con un correo ficticio como en `GET /v1/models`. La respuesta del catálogo indicó rechazo de la clave, sin permisos concretos reportados. No hubo una decisión exitosa ni consumo informado. [Referencia de la API](https://developers.openai.com/api/reference/resources/decisions/methods/create) |
| Plugins web para notas y correo | Catálogo, navegador y calendario de Gennie reales sobre páginas ficticias de loopback. Cuatro lecturas con reinicio del navegador entre revisiones. Una nota con campo vacío y un correo nuevo registrados sin repetir la referencia. Cero inferencias. |
| Plugin de correo, Jev y aviso por plantilla | Activación desde la herramienta del chat con recibo. El calendario detectó el correo ficticio después de reabrir Gennie Web. Jev eligió avisar con plantilla y consumió 443 tokens de entrada y 33 de salida. Actividad confirmó una entrega en el chat de origen mientras otro seguía activo. Cero llamadas al LLM. |

[Prueba real de escalamiento](../../bootstrap/src/runtime_tests.rs) · [Sonda de criterios](../../bootstrap/src/executions/monitoring.rs) · [Conector de Recordatorios](../../scripts/connectors/README.md)

La sonda de notas y correo admite `GENNIE_PROBE_WEB_JEV_ENV` con la ruta absoluta al archivo de configuración. En esa modalidad compartió únicamente el cuerpo de un correo ficticio, con presupuesto de una consulta al Guía y cero al LLM. Completó cuatro lecturas en 130,54 s, detectó el campo vacío de la nota y guardó un solo aviso por el correo nuevo. El navegador, las recetas y los chats se aislaron en el entorno temporal. La sesión autenticada de correo y la recuperación en WhatsApp Web quedan fuera de esta evidencia. [Sonda reproducible](../../scripts/probes/monitoring_web_plugins.py)

### G3 · 2026-12-09 · Revisión de cierre

Se actualizaron los contratos de ejecución, proactividad, propuestas, Plugins, persistencia y Actividad. Para mantener las revisiones programadas, la instancia local debe permanecer abierta y el equipo debe poder ejecutar sus procesos.

La revisión de la documentación de Plugins web distingue el seguimiento v1 de las preparaciones históricas. También deja explícita la cobertura exigida para valorar mensajes y el soporte vigente para lecturas MCP verificadas. [Plugins web](../decisions/web-plugins.md#recorridos-autenticados-con-estado) · [Activación v1](../decisions/assignment-execution.md#seguimiento-con-contrato-v1)

La revisión del checkout con la sonda optativa de Recordatorios pasó 700 pruebas Rust en serie, con 80 optativas omitidas en la suite general. Pasaron la compilación del dashboard, formato, Clippy, invariantes y la comprobación del diff. La sonda de Recordatorios se ejecutó por separado con EventKit real. El receptor Business del ensayo previo quedó verificado en loopback con mensajes ficticios.

La revisión posterior al preflight de cobertura y a la primera sonda del plugin de correo con Jev pasó 701 pruebas Rust del workspace, con 81 optativas omitidas. Pasaron Clippy del workspace con todos los targets y avisos como errores, la compilación del dashboard, formato, invariantes y revisión del diff. La suite usó datos temporales y loopback. El catálogo web local revisado publicaba la receta de Recordatorios. Las recetas de notas y correo se verificaron en el catálogo temporal.

### Validación de cobertura al activar desde Gennie · 2026-12-09

La revisión de E2 encontró que una ventana web podía obtener un recibo para un filtro de mensajes aunque el ejecutor solo confirmaba novedades semánticas con cobertura completa. La preparación de la receta verificada ahora publica su contrato de seguimiento y el ejecutor pide cobertura completa del ámbito e identidad estable con el campo acordado antes de programar el filtro. El constructor recibe el mismo requisito y debe declarar una ventana si esa es la cobertura observada. [Contrato de activación](../decisions/assignment-execution.md#seguimiento-con-contrato-v1)

La prueba por la herramienta del chat rechazó una fuente sin esa cobertura y una con otro campo de identidad. Con el campo correcto devolvió el recibo sin ejecutar la fuente. Pasaron 113 pruebas de Encargos, 71 del backend y dos del catálogo web. Pasaron Clippy para Encargos, Plugins y el backend, formato, invariantes y revisión del diff. La sonda con las recetas de notas y correo volvió a pasar en 136,26 s, con cuatro lecturas, un reinicio y una sola novedad de correo. Se usaron páginas ficticias y un perfil temporal. Esto acredita la validación del contrato y el recorrido local. [Regresión del chat](../../apps/assignments/src/execution/tests.rs) · [Sonda web](../../scripts/probes/monitoring_web_plugins.py)

### Cierre de E2, G2 y G3 · 2026-12-09

La prueba final hizo tres revisiones programadas por cada plugin. Las dos recetas declararon cobertura completa e identidad estable en sus páginas ficticias. Encargos detectó una descripción vacía, conservó la referencia de correo al reiniciar Gennie Web y registró el correo que llegó mientras el navegador estaba cerrado. La última revisión reconoció ambos correos y no generó novedad, consulta al Guía ni omisión por presupuesto. [Sonda de seis lecturas](../../bootstrap/src/runtime_tests/reminders_probe.rs#L72)

La activación desde el chat devolvió el recibo, Jev tomó una sola decisión y Gennie guardó un aviso por plantilla en el chat de origen. Jev reportó 443 tokens de entrada y 33 de salida. No hubo turnos del LLM. La sonda pasó en 191,30 s. La comprobación directa de OpenAI Decisions quedó registrada como rechazo HTTP 401 de la credencial configurada. El cierre acredita Plugins y Jev en el recorrido indicado, con datos ficticios, sin sesiones autenticadas de correo.

### Proveedor y modelo por empleado · 2026-12-09

La ficha de cada empleado reúne proveedor, modelo e instrucciones. El Guía puede seleccionar OpenRouter u OpenAI directo. Encargos toma la configuración del perfil, conserva los campos consentidos y respeta los límites explícitos de los planes anteriores. Los borradores y avisos contextuales también usan el mismo perfil. La sonda del dashboard guardó OpenAI directo, GPT-6 Luna y las instrucciones del Guía en una revisión, y comprobó el proveedor de Asistente y Constructor en sus fichas. Pasaron 200 pruebas Rust, Clippy, formato, invariantes y compilación del dashboard. Las pruebas de ambos proveedores usaron respuestas locales controladas. [Contrato del Guía](../decisions/proactivity.md#contrato-de-elección-para-encargos)

### Continuidad ante indisponibilidad de la fuente · 2026-12-09

La prueba del ejecutor reprodujo una pausa al fallar la comprobación previa. Con la corrección, una fuente ocupada o temporalmente indisponible deja una ocurrencia omitida y conserva la fecha siguiente. Las pruebas con reloj y fuentes controladas confirmaron la ejecución posterior, la conservación del cursor paginado y la distinción entre contención web o MCP y una revisión humana pendiente. La comprobación usó datos sintéticos. [Comportamiento del ejecutor](../decisions/assignment-execution.md#indisponibilidad-temporal-de-la-fuente)

[Propuestas]: ../decisions/assignment-proposals.md
[Ejecución local]: ../decisions/assignment-execution.md
[Proactividad actual]: ../decisions/proactivity.md
[Valoración contextual]: ../decisions/contextual-notices.md
[Entrega de resultados]: ../decisions/assignment-notices.md
[Arquitectura local]: ../architecture/overview.md
[OpenAI Decisions]: https://developers.openai.com/api/docs/guides/decisions#select-from-fixed-options
[Jev]: https://openrouter.ai/typesafe/jev-1.14
[Webhooks de WhatsApp Business]: https://developers.facebook.com/documentation/business-messaging/whatsapp/webhooks/overview/
