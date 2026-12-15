# D-031 — Ejecución local explícita de Encargos

29 de octubre de 2026. Continuación parcial de D-025, D-028 y D-030. La ficha permite configurar una función concreta, revisar parámetros y activar su calendario; registrar o aceptar una propuesta no activa nada. Mantiene el estilo general y la navegación lateral. El goal de chats/agentes sigue activo.

## Propiedad y permisos

Assignments posee calendario, políticas y diario de intentos. Bootstrap compone un único Runner con un adaptador al Controller existente de Plugins; no añade otra instancia de navegador o cliente MCP, nuevo AppModule, HTTP, bus o ejecutor del sistema operativo. Los plugins siguen utilizables sin Encargos. No hay inferencia para calcular horarios o ejecutar una función configurada.

La API humana execution_request admite consulta, configuración, pausa, actividad paginada, detalle de un intento y comprobación de resultado. La activación y la pausa también se publican en MCP para el chat bajo petición del usuario; la reconciliación de efectos inciertos sigue siendo humana. Se fijan ID, instance_id y revisión del encargo, documento completo, función, revisión del plugin, parámetros objeto JSON, vía y política de retraso/vencimiento. Solo se configura un encargo activo con método y autorización explícitos; guardar pausada también valida estos datos. Cada instancia admite una política de entrega y otra de preparación. El control de revisión impide sobrescribir cambios concurrentes. No se eligen destinatarios ni parámetros obligatorios por defecto.

La preparación de Plugins comprueba revisión, contrato, permisos y resultados pendientes sin ejecutar ni abrir transporte. Para web exige verificación funcional de esa revisión; para MCP verifica esquema y permiso, sin confundir disponibilidad con verificación de efectos. Antes de cada envío se repiten estas comprobaciones y las del documento. Un cambio del encargo o de permisos/función detiene esa configuración; no se actualiza silenciosamente para seguir actuando. Los parámetros/cuerpos quedan en SQLite local con los mismos permisos de la base, no en logs ni en prompts de la guía.

## Funciones JavaScript de Gennie

El documento fija `method.plugin_id`, las funciones alternativas en `method.functions`, una aplicación web con la URL del sitio y la autorización de la vía `web`. El asistente obtiene el destino de `plugin_script_catalog` o de `method_resolution.selected.target`. La ficha de Encargos lo propone al configurar una política. Por ejemplo, una función verificada puede tener este destino.

```json
{"kind":"script","plugin_id":"tablero","key":42,"function":"consultar","revision":3}
```

La configuración comprueba el origen, la identidad y la revisión. Una edición o una reinstalación exige seleccionar la nueva referencia. Cada ejecución vuelve a comprobar la identidad, la revisión, los permisos y los argumentos. La prueba coincidente de una función de Ca2Web Boss solo acredita esa función. Las rutinas importadas requieren una ejecución satisfactoria en la revisión actual. Las lecturas programadas usan el modo de solo lectura. Las acciones aprobadas por el usuario siguen la autorización y los parámetros fijos de `monitoring.approved_actions`.

Una función para seguimiento declara `monitoring.fields` y `monitoring.identity_field` en el manifiesto. Necesita una ejecución completa que devuelva `items` con los campos declarados, identificadores únicos y `complete` verdadero. Una lectura parcial no establece la primera verificación ni acredita ausencias. Un fallo transitorio de lectura conserva la evidencia de la revisión para la siguiente ejecución. El calendario permanece en Encargos.

## Calendario y actividad

Se usa el horario existente: notify_at puntual o recurrence diaria/semanal con zona IANA para entrega; preparation.interval_minutes para preparación, anclado al instante de configuración y calculado en UTC. No se inventa un segundo horario. Jiff usa los archivos de zona del sistema; ver dependencias. Para una hora repetida se elige explícitamente la primera o segunda ocurrencia, una sola vez. Para una hora inexistente se omite o desplaza hacia adelante. UTC se persiste canónicamente; la UI distingue la zona del encargo de las fechas mostradas en hora del equipo.

El worker serial espera hasta la siguiente ocurrencia con comprobación de reloj cada sesenta segundos como máximo mientras haya calendario activo. No mantiene lock SQLite durante IO. En reposo/reinicio, skip_missed considera el pendiente guardado y omite lo que exceda el retraso permitido; run_latest toma solo el pendiente más reciente. Ambos avanzan al futuro sin reproducir una cola histórica. Retraso máximo de 1..1440 minutos, vencimiento opcional y validación antes de enviar. Un retroceso del reloj no repite la misma ocurrencia.

Solo opera mientras Gennie siga abierto y el equipo pueda ejecutar procesos. Salir de la TUI termina los servicios. No despierta macOS ni ejecuta con la aplicación cerrada. Bootstrap adquiere el bloqueo exclusivo junto a SQLite después del registro y antes de migrar o iniciar los módulos. El Runner conserva el descriptor hasta cerrar. Un archivo de bloqueo existente puede quedar libre cuando termina la instancia. El despacho de funciones requiere Assignments y Plugins activos. D-032 también mantiene un Runner con Assignments y conversación activos aunque Plugins esté apagado: solo entrega resultados pendientes al bot, sin despachar funciones ni avanzar calendarios. Si faltan Plugins y conversación, queda Controller::view para consultar, pausar y revisar. No activa módulos en caliente ni altera configuraciones existentes al migrar.

## Persistencia, incertidumbre y cierre

0006 añade políticas, versiones inmutables y ejecuciones al namespace histórico events; conserva 0001..0005 y todos los planes. Las filas de ejecución sobreviven a borrar un encargo; un número reutilizado no hereda sus políticas. UNIQUE(policy_id, scheduled_at) evita duplicar una ocurrencia incluso tras cambiar revisión. Primero se reserva y avanza calendario en transacción; luego se marca running antes del efecto. Nunca se vuelve a enviar automáticamente ese intento.

La función que informa éxito produce succeeded según su contrato. Un rechazo confirmado puede pausar la política. Un resultado ambiguo bloquea la función hasta que el ejecutor acredite una [lectura recuperable](#rearme-automático-de-lecturas-interrumpidas) o se compruebe el efecto. Si falla la persistencia de un recibo o se reinicia Gennie, el ejecutor recupera las reservas antes de admitir otro envío. Cambiar parámetros, función o revisión conserva los bloqueos por incertidumbre pendientes de esa política.

La comprobación humana no tiene opción inicial, conserva el documento/función/parámetros originales del intento y deja la política pausada. Reanudar exige volver a configurar. MCP conserva además su diario propietario y bloqueo por herramienta: si existe mcp_attempt_id se enlaza a Plugins para revisar allí también; comprobar Encargos no cierra ese otro recibo. No se afirma idempotencia externa ni equivalencia semántica entre funciones, ni cobertura del uso manual web con efectos inciertos.

Resultados hasta 128 KiB por intento; si exceden el límite se registra omisión. El listado devuelve hasta cincuenta resúmenes por cursor y carga el cuerpo/versión individualmente. Los errores libres del transporte no se persisten. Las revisiones de UI se publican después del commit, incluidos reserva, recuperación y reconciliación. Al salir se marca stop antes de cancelar los transportes propietarios, se drenan las peticiones humanas, une el Runner y cierra SQLite al final. No se deshace un efecto enviado; pausar solo impide los siguientes.

## Evidencia y pendientes

Pruebas con reloj controlado cubren mes/año, Bogotá, cambios DST de Nueva York, salto civil de Apia, coalescencia, retroceso, permisos/documento editado, vencimiento, errores de reserva/confirmación, pausa durante IO, exclusión de instancia y recuperación de archivo SQLite con versión original. Los preflight de web/MCP prueban ausencia de ejecución/transporte/recibo en sus fixtures. Compilación y UI se registran en testing.

La sonda optativa installed_scheduler_mcp_executes_once_and_does_not_repeat_a_lost_response pasó en 5,82 s usando Codex CLI instalado como transporte MCP stdio, servidor Python y contador propios: dos efectos, uno confirmado y otro cuya respuesta se perdió después del cambio, cero reenvíos automáticos. Sin autenticación, inferencia, cuentas, perfil personal ni construcción; fixture e hijos retirados. Una muestra no demuestra semántica de servicios reales.

D-032 continúa la entrega de resultados por el bot con origen durable y D-034 implementa valoración contextual de preparación mediante guía→bot bajo consentimiento separado. Continúan la evaluación semántica amplia, interacción nativa/accesible restante y comparación empírica. Los mecanismos del sistema operativo solo se incorporan si se solicitan; no se promete ejecución con Gennie cerrado. La actividad técnica no se presenta como notificación ya enviada al usuario. La [auditoría del plan](../verification/plan-audit.md) distingue reloj controlado, temporizador real y pruebas físicas aún no acreditadas.

Nueve widgets nuevos verifican parámetros obligatorios, activación apagada, cadencia de preparación sin entrega, revisión concurrente/borrador, pausa por revisión, actividad paginada y comprobación sin elección inicial. Doce capturas de configuración/error cubren seis combinaciones claro/oscuro, ventana amplia/mínima y texto al 150 %; dieciocho mediciones de controles/error, mínimo 5,25780:1. Cuatro flujos adicionales con FRB/dylib/SQLite reales guardaron cuatro pausas y cuatro comprobaciones humanas sobre intentos ficticios preexistentes, sin ejecutar funciones ni modificar planes. Fixture cerrado y retirado; cuatro capturas adicionales. No equivalen a interacción física del runner o VoiceOver.


## Foco de validación y configuración nativa

Tres regresiones macOS reprodujeron foco perdido en retraso/JSON/horario ausente. Se registran nodos/anclas propios y se enfoca el primer FormFieldState inválido en orden visual, sin cambiar validadores o estilo. Catorce afectados y 382 Flutter/49 optativas, análisis/release/firma correctos; doce capturas RGBA iguales y contraste software mínimo 5,25780:1 con muestra correcta del botón. El [recorrido nativo mínimo/oscuro/150 %](../verification/native-execution-editor.md) verificó errores/foco, guardar pausada y reabrir sin activar horarios o avisos, cero llamadas y Salir 0. No acredita VoiceOver ni efectos externos; la retirada de error durante edición se continúa en el seguimiento siguiente.


El [seguimiento de validación durante edición](../verification/native-execution-editor.md#seguimiento-retirar-el-error-durante-edición-y-enfocar-función) retira errores locales al corregir cada control sin guardar ni validar todos los campos intactos. Incorpora también Función al foco de campos inválidos. Cinco casos macOS finales, dieciséis afectados, 384 Flutter/49 optativas y análisis/release/firma correctos; doce capturas saludables iguales. El release normal verificó Consulta/retraso corregidos con cero escrituras previas, una política pausada y Salir 0. No acredita interacción física del selector Función o JSON ni cambia permisos/estilo.


El [recorrido nativo de actividad/revisión/pausa](../verification/native-execution-review.md) verifica consulta y pausa con Plugins/conversación apagados sobre intentos ficticios precargados. Conserva cancelación sin resolver, revisión sin elección inicial, parámetros originales y actividad vacía como observaciones del primer proceso, cuyo guard de bytes falló. La repetición con comparación estricta de valores JSON pasó comprobación+pausa, cuatro intentos sin otros envíos, versiones/documentos conservados y Salir 0. No cambia runtime ni demuestra otro efecto del temporizador o servicio externo.


## Próxima fecha en la lista

La proyección de lectura upcoming_execution_times pertenece a Assignments: máximo cien IDs positivos visibles, unión por instancia, políticas enabled/active, versión y documento activos/vigentes, mínimo por instante persistido. Sin preparar, recomputar calendario o ejecutar; no añade migraciones. Bootstrap traslada el opcional al snapshot/FRB y Flutter lo presenta en hora local como fecha prevista. La [verificación](../verification/assignment-next-execution.md) incluye mínimo/pausa/obsolescencia/identidad/lectura, reapertura y cuatro estados nativos sin Runner; no promete ejecución con el producto cerrado o una función indisponible.

### Fallo de lectura controlada

La función `gmail_inbox` se resuelve como vía web y exige autorización web vigente. Si el host confirma que un intento de lectura controlada terminó sin resultado y no requiere revisión, la ocurrencia se registra como `rejected` con código `controlled_read_failed`, sin afirmar éxito ni pedir una comprobación de efecto. No se repite esa ocurrencia inmediatamente; una política recurrente conserva sus próximas ocurrencias autorizadas. El detalle muestra «Lectura fallida» y la comunicación del bot no afirma que la ejecución estuviera pausada o no se enviara. Un programa o resultado sin clasificación confiable sigue siendo incierto y mantiene la revisión humana.

### Solapamiento con otra ejecución web

Si el navegador informa que la misma función tiene un intento activo, Encargos registra la ocurrencia que quedó sin enviar como `skipped` con código `target_busy`. Aplica durante la comprobación previa y también si la otra llamada llega entre esa comprobación y el despacho. El calendario conserva la siguiente ocurrencia ya calculada. En la preparación con seguimiento contextual la omisión se consulta en la actividad. Los demás avisos que correspondan a una política con entrega explican que la función estaba ocupada. La ejecución explícita por chat espera en el navegador y revalida el intento anterior al obtener su turno. Una incertidumbre pendiente de otra política sobre esa función omite la ocurrencia como `target_review_pending` mientras conserva las fechas siguientes.

La regresión con reloj controlado reproduce la pausa anterior y verifica tres ocurrencias: lectura, omisión por solapamiento y siguiente lectura. El fixture del navegador distingue la llamada activa de su resultado incierto tras cancelar y confirma que la llamada bloqueada no llega al transporte. La suite del workspace se verificó en serie con 656 pruebas correctas y 75 optativas omitidas, sin usar la cuenta de iCloud.

### Indisponibilidad temporal de la fuente

Los adaptadores web y MCP traducen la contención confirmada a `target_busy`. Una comprobación previa sin respuesta utilizable registra la ocurrencia como `skipped` con el código `preflight_unavailable`. Lo mismo aplica si el navegador confirma un plazo agotado o su indisponibilidad antes del envío. Se conserva la próxima fecha ya programada y se vuelve a validar la fuente en esa fecha. El seguimiento conserva el último cursor confirmado.

Un bloqueo confirmado por permisos, revisión, destino o contrato sigue impidiendo el envío. Las pausas solicitadas se administran mediante la configuración habitual.

### Cierre mientras hay una revisión en curso

Al cerrar Gennie, el coordinador deja de admitir ejecuciones y concede al ejecutor hasta cinco segundos para confirmar el intento ya despachado mientras el navegador y los demás transportes siguen disponibles. Si vence esa espera, cierra los transportes, deja que se registre el resultado de la interrupción y une los workers antes de cerrar SQLite. El intento que conserva evidencia insuficiente queda para revisión según el contrato de la fuente. La espera no reactiva políticas pausadas ni vuelve a despachar una ocurrencia.

La prueba con transporte simulado cubre tanto el recibo que llega dentro del plazo como el resultado incierto al agotarlo. En ambos casos se registra un solo envío.

### Rearme automático de lecturas interrumpidas

Al arrancar y periódicamente, el ejecutor comprueba sus políticas pausadas por un intento interrumpido o sin recibo. Para una lectura web controlada exige el documento, destino y permisos vigentes, la función publicada y verificada en la misma revisión y, si quedó un recibo pendiente en Browser, su identidad exacta. La comprobación consulta metadatos locales sin abrir el sitio. Las escrituras con resultado incierto conservan la comprobación humana. Una pausa manual incrementa la revisión de la política y excluye el intento anterior del rearme.

Cuando se acredita una lectura, se conserva el intento como `interrupted_read`, se descarta cualquier aviso de pausa aún pendiente y se habilita la siguiente fecha futura del calendario. Se conservan la cadencia, la autorización y el último resultado confirmado. El intento interrumpido nunca se vuelve a despachar. La recuperación de Browser es idempotente para poder completar el rearme tras una caída entre ambas escrituras. Las regresiones usan reloj controlado y prueban el arranque del worker, el bloqueo de una operación sin evidencia de lectura y la pausa manual.

La sonda `reopening_rearms_a_legacy_web_read_through_the_embedded_worker` conecta bootstrap, Encargos y Browser con el worker embebido. Parte de una política sin próxima fecha en SQLite temporal y comprueba tras reabrir que recupera la fecha original y registra el intento como interrumpido. Usa un catálogo ficticio y comprueba que no se crea un perfil de Chromium.


## Activación desde el chat

El usuario puede pedir un informe periódico y completar su activación desde la conversación, sin abrir Encargos. Assignments publica `assignments_execution_policies`, `assignments_execution_activate` y `assignments_execution_pause`; usa el mismo Controller/Runner y sus comprobaciones de función, revisión, método, autorización y bloqueos por incertidumbre. No activa por el mero registro de un documento ni por publicar un candidato: el bot verifica la función, vincula el método y solicita una configuración explícita con las revisiones actuales. Una petición recurrente aceptada con horario y alcance autoriza completar ese paso, sin exigir otra confirmación técnica.

El host obtiene el destino del hilo emisor real; el modelo no suministra IDs de destinatarios, época ni hilo. La época se contrasta antes de configurar. La consulta de políticas expone metadatos de programación sin argumentos ni resultados privados y distingue si los avisos van al chat actual. La activación exige parámetros del contrato de la función y conserva el calendario del documento; no ejecuta inmediatamente. Si el chat omite la vía de ejecución, el host elige preparación para documentos con `follow_up` o `monitoring` y entrega para los demás. Las opciones predeterminadas incluyen omitir ocurrencias perdidas, cinco minutos de tolerancia y DST primera/omitir; puede usar opciones explícitas acordadas, incluido vencimiento. Una revisión concurrente se rechaza y se consulta antes de reintentar; no se duplica una ocurrencia ni se elude una incertidumbre. La pausa no deshace un efecto enviado.

La primera activación desde el chat de una preparación con `follow_up` aplica el [permiso predeterminado de Decisions](contextual-notices.md#acuerdo-y-alcance). El recibo de activación y la consulta de políticas muestran el permiso guardado en `guide_authorized`.

Bootstrap registra las herramientas con un proveedor del Controller que se enlaza al terminar el arranque. No añade otro ejecutor ni conexión, no inicia módulos apagados y conserva la secuencia de cierre. La disponibilidad de herramientas se anuncia como tal; el estado real del ejecutor y la fecha próxima vienen del recibo de la configuración. Las instrucciones personalizadas existentes se preservan, retirando solo las afirmaciones obsoletas que prohibían activar desde el chat.


La espera de una construcción no requiere explorar en paralelo la misma aplicación. `plugin_build_wait` lee el estado del trabajo del chat emisor, contrasta su origen y permite cancelar la espera sin cancelar el constructor. Cada espera dura como máximo 60 segundos; agotarla devuelve el estado pendiente y no es un fallo ni un plazo del trabajo. El registro que inicia preparación anuncia esa herramienta. Se incorpora tras observar en una prueba natural que una respuesta terminó por un fallo del navegador mientras el constructor seguía verificando correctamente; no se cuenta ese intento como activación automática ni se borra su evidencia.

La [campaña de activación desde chat](../verification/chat-execution-activation.md) registra tres entregas reales de LinkedIn/Gmail, reprogramación y pausa desde peticiones naturales, los fallos iniciales conservados y la limpieza final de ambos catálogos.


### Continuación sin bloquear el chat

El bot ya no espera al constructor mediante plugin_build_wait. Al publicar una preparación procedente del chat, el worker de delegaciones usa una sesión técnica del mismo bot con herramientas de consulta, vinculación del método y activación limitadas al encargo original. Bootstrap reutiliza Assignments/Controller; no añade otro Runner ni reglas de calendario. La preparación manual o histórica no concede esta continuación. Registro/instancia/revisión/origen se contrastan antes de actuar, y la operación reservada no se repite al recuperar su envío. Ver [pruebas y límites](../verification/background-conversation.md).

## Seguimiento con contrato v1

El documento de Encargos conserva `monitoring.version=v1` junto con `preparation.interval_minutes`, `method` y `authorization`. La fuente guarda nombre, ámbito, campo de identidad y argumentos de la lectura. Las condiciones de vencimiento y cambio son locales. Un filtro de mensajes añade los criterios semánticos y los campos que el usuario permite compartir con el Guía. Las opciones guardadas incluyen registrar, avisar con una plantilla, escalar y proponer una ampliación. El plan también puede guardar acciones concretas aprobadas por el usuario. El destino se elige entre Actividad y chat. En una activación desde el chat, el controlador registra la sesión emisora como destino de entrega cuando el plan pide chat. En la ficha se usa una sesión comprobada por el mismo controlador.

La activación valida la revisión del encargo, la función vinculada, la vía autorizada, la cadencia y los argumentos exactos del ámbito. El navegador publica los campos declarados de la receta verificada sin ejecutar la consulta. Se admiten proyecciones de listas de registros y colecciones `tracking` de lectura controlada con un paso `read` de primer nivel. El seguimiento v1 también admite herramientas MCP habilitadas que acrediten solo lectura y declaren los campos estructurados de su salida. Si faltan campos de salida o argumentos requeridos, la herramienta indica cuáles y no crea la política. [Fuentes MCP](mcp-plugins.md)

Para `important_message` en fuentes web, la receta debe declarar cobertura completa del ámbito e identidad estable con el campo acordado en el plan. Si el catálogo solo declara una ventana, una identidad visible u otro campo de identidad, el chat y la ficha indican el requisito antes de programar la revisión. La cobertura efectiva y el truncamiento se comprueban de nuevo en cada lectura.

El recibo se devuelve después del commit con ID, revisión, estado, última revisión registrada, próxima ocurrencia y bloqueo cuando corresponde. La ficha usa la misma proyección. Cada ocurrencia v1 vuelve a comprobar la fuente y el destino. Las políticas y recibos anteriores omiten `monitoring` y conservan su interpretación y consentimiento. [Evidencia de la activación](../plans/proactividad-encargos.md#historial-de-avance).

### Referencia, cursor y cola

`processing=observing` indica que el Runner registra lecturas y novedades. La migración 0011 añade el progreso, las novedades y la cola en tablas de Encargos. El progreso pertenece a la instancia, revisión del documento, revisión de fuente y argumentos vigentes. Un adaptador entrega los campos observados, identidad estable o aproximada, cobertura y, al paginar, una versión compartida y el próximo cursor. El adaptador web usa una ventana por defecto. Una receta controlada con identidad estable puede declarar `tracking.coverage=complete` si comprueba todo el ámbito. Un resultado truncado, fallido u omitido por solapamiento conserva el progreso previo.

Cada página que se acepta confirma sus datos proyectados y el cursor junto con el recibo del intento. La página final confirma la referencia comparable y las novedades en la misma transacción. Un cambio de versión al paginar descarta la acumulación y vuelve a solicitar la primera página. Tras una interrupción del ejecutor se relee desde el último cursor confirmado. El diario del navegador conserva sus comprobaciones independientes. La primera lectura establece la referencia. `include_existing` permite valorar sus mensajes únicamente cuando se acordó expresamente.

Las novedades tienen una clave única por instancia, observación y condición. Los registros repetidos no crean otra novedad. Una ausencia requiere cobertura completa e identidad estable sin ambigüedad en esa lectura. Las coincidencias aproximadas o duplicadas no se presentan como alta, eliminación o finalización. La referencia conserva huellas de los campos comparables y los valores acotados necesarios para las reglas locales. Los resultados mostrados por el diario contienen metadatos, sin cuerpos de mensajes.

La cola admite 512 trabajos pendientes o en curso. Guarda solo los campos consentidos que necesita una valoración, con un máximo de 8 KiB por trabajo. Si se agota el cupo o falta contexto, conserva la novedad y su motivo en el diario. El worker reserva antes de consultar al Guía, confirma el recibo y encola una entrega autorizada en la misma transacción cuando corresponde. Una reapertura marca incierta la valoración en curso. El envío al buzón local sí se puede recuperar porque tiene una clave idempotente. Las plantillas locales usan [recibos de entrega](assignment-notices.md#plantillas-locales-de-seguimiento). La migración 0015 guarda los metadatos del [contrato de elección](proactivity.md#contrato-de-elección-para-encargos). [Seguimiento y evidencia](../plans/proactividad-encargos.md#historial-de-avance).

### Vencimientos locales

El Runner programa un vencimiento cuando la lectura identifica de forma estable la tarea y acredita su estado pendiente y su fecha. Una marca ISO 8601 con desplazamiento se interpreta como instante. Una fecha y hora local usa la zona del documento si corresponde a un único instante. Una fuente que confirma el día completo usa `{"date":"AAAA-MM-DD"}`. El vencimiento se programa al empezar el siguiente día civil en la zona del encargo y el aviso muestra la fecha original. Un texto sin hora sin ese formato explícito, una fecha inválida y las horas ambiguas o inexistentes quedan sin programar. El temporizador opera con precisión de segundos y redondea una fracción hacia arriba.

La migración aditiva 0012 conserva cada candidato y su recibo local por condición, identidad y fecha. El sondeo actualiza los candidatos en la misma transacción que la observación y el intento. Una nueva fecha sustituye la anterior. Una tarea completada, una fecha retirada o una identidad duplicada desactivan el candidato de esa fila. Una ventana sin la tarea no acredita su desaparición. Una lectura completa puede retirar candidatos de entradas ausentes. El diario conserva un vencimiento detectado aunque una lectura posterior retire su candidato de aviso.

Una condición `deadline` con `notify_before_minutes` de 1 a 525 600 programa un aviso previo si la tarea sigue pendiente. Para recibir un aviso previo y otro al vencer, el plan declara dos condiciones sobre los mismos campos, con anticipación en una y con la configuración predeterminada en la otra. La migración 0018 guarda la hora del aviso y el título observado cuando está disponible. Cada condición tiene su propio recibo. Si se conoce la tarea después de vencer, solo es elegible la condición sin anticipación. Al crear un seguimiento continuo, el asistente recibe instrucciones de incluir esa condición además de los preavisos acordados, salvo que el usuario limite el alcance a avisos previos. Los planes existentes conservan las condiciones guardadas.

La migración 0019 conserva el día civil de las tareas de día completo junto a su instante de vencimiento. Releer un mismo plazo pendiente reutiliza el recibo, aunque el primer sondeo haya ocurrido después de su fecha.

El Runner despierta en la primera fecha elegible entre sondeos y vencimientos. Si coinciden, revisa primero la fuente. La evidencia caduca tras un intervalo de revisión contado desde la lectura de cada fila. Una página antigua, un sondeo incompleto o un solapamiento no prolongan esa vigencia. Si una fecha pasa mientras la evidencia está caducada, el Runner espera otra lectura que confirme que la tarea sigue pendiente. El resultado se registra una sola vez al volver a evaluar tras una reapertura. La ficha distingue la próxima ejecución del próximo vencimiento observado y el diario expone el recibo local. La detección registra el resultado y, si el plan lo permite, deja pendiente un [aviso local](assignment-notices.md#plantillas-locales-de-seguimiento). [Evidencia de C1](../plans/proactividad-encargos.md#historial-de-avance).

### Texto vacío e inactividad observada

`empty_field` registra texto explícitamente vacío o compuesto por espacios en una entrada identificada. Una clave ausente, `null` o un valor de otro tipo queda sin confirmar para esta regla. `inactivity` observa solo los campos acordados. Un cambio en otro campo no reinicia la comparación. Si se pacta `after_minutes`, el hallazgo espera a que se cumpla ese plazo en una lectura comparable. Sin plazo, la primera repetición comparable basta.

«Sin cambios observados desde» exige dos o más lecturas de la misma entrada, con identidad estable, los mismos campos disponibles y la misma cobertura comparable. El inicio se conserva mientras la sucesión nominal de lecturas siga confirmándose. Un cambio del contenido observado, una entrada ausente o ambigua, una lectura incompatible o una revisión omitida obligan a establecer de nuevo la referencia. Las páginas se comparan al confirmar sus instantáneas. Una reapertura conserva la evidencia si las siguientes lecturas siguen siendo comparables.

La migración 0013 guarda un hallazgo por condición, entrada y primera lectura de la secuencia. Cada lectura comparable que lo mantiene actualiza el límite de confirmación del mismo hallazgo. Se confirma junto con la observación y lo muestran el detalle del intento y el chat autorizado. El registro conserva nombres de campos y marcas de tiempo. Las reglas usan las huellas ya proyectadas y no requieren inferencia. Un plan con permiso de entrega prepara una [plantilla local](assignment-notices.md#plantillas-locales-de-seguimiento) al registrar un hallazgo nuevo. [Evidencia de C2](../plans/proactividad-encargos.md#historial-de-avance).

### Oportunidades de ayuda

`relevant_item` aplica los criterios acordados a entradas de una colección completa con identidad estable. Observa solo `watch_fields` y registra la aparición, el cambio confirmado o un primer pendiente durante la referencia inicial cuando `include_existing` está habilitado. Si el plan define `unchanged_after_minutes`, también ofrece una valoración al cumplirse ese plazo con el mismo contenido observado. Un nuevo cambio reinicia ese plazo. `active_when` omite los elementos inactivos de la revisión inicial y de inactividad, y permite observar su cierre o reapertura a partir de un cambio de estado. `null` en un campo acredita que la fuente lo devolvió vacío de valor. Una clave ausente no acredita una retirada.

Las oportunidades usan el diario del Guía. La elección puede guardar la observación, escalarla para redactar un aviso contextual o seleccionar las acciones previamente aprobadas del plan. `notify_template` sigue disponible para los hechos locales del mismo plan. Con acuerdo explícito, `use_chat_context` añade al Guía el contexto reciente del chat de origen. Puede usarlo para respetar respuestas o aplazamientos al evaluar una intervención. El texto de la fuente se trata como datos. Un sondeo idéntico reutiliza la referencia y no genera otra consulta hasta que se cumple una condición nueva.

Los cambios de cadencia, destino de entrega, criterio de valoración o estilo de la plantilla conservan la referencia cuando se mantiene la misma fuente, el ámbito y los permisos de lectura. Al reactivar, el ejecutor vincula la referencia y los vencimientos deduplicados a la nueva revisión. Los trabajos pendientes de la revisión anterior pierden vigencia. Si cambia la cadencia, el destino o el fin de la ejecución, los vencimientos que aún no se detectaron esperan una lectura nueva.

## Acciones delegadas por Encargos

Una acción de `monitoring.approved_actions` guarda el alcance, la función y revisión de Plugins, la vía, los parámetros fijos y, cuando aplica, el destinatario con el parámetro que lo identifica. Una edición local del usuario o la aplicación humana de una propuesta puede conceder ese permiso. Desde el chat se conservan las acciones del plan al editar datos ajenos a su alcance. Un cambio de criterio, fuente, método o autorización con efectos posibles pasa por revisión humana.

El Guía recibe opciones identificadas por `action.<id>`. El host comprueba que la opción existe, reserva el trabajo y lee los parámetros de la revisión acordada. Revalida contrato, permisos de Plugins, destinatario y origen antes de invocar la función. `propose_action` prepara una pregunta en Propuestas, vinculada a la novedad. El usuario decide si aporta y aprueba una acción concreta.

Actividad vincula el intento del ejecutor con el recibo de Plugins. Tras una caída con el efecto reservado, la recuperación registra la incertidumbre y el ejecutor conserva el intento para comprobación. Si Plugins registró su propio intento incierto, la revisión del efecto se hace en la ficha de la fuente. Una nueva ejecución requiere autorización vigente. [Evidencia](../plans/proactividad-encargos.md#historial-de-avance)

Las acciones de Gmail por conversación observada vinculan el único argumento `id` con una identidad del seguimiento. La función de traslado debe pertenecer a la misma revisión del plugin y usar un transporte controlado de archivo o Papelera. El Guía solo elige una opción aprobada. El navegador vuelve a leer el cuerpo y compara su huella antes de intentar el traslado. Si falta la lectura o cambió su contenido, el intento termina antes del efecto. El recibo del traslado se guarda junto con el aviso al chat autorizado.

### Informe de seguimiento

La opción `daily_report` permite conservar un hallazgo para la entrega programada. La política de entrega usa la recurrencia del encargo en su zona, mientras que una política de preparación independiente sigue la cadencia de lectura. El informe consulta el diario entre el último corte confirmado y el corte actual. Resume lecturas, clasificaciones, traslados y resultados inciertos. Puede incluir las referencias acotadas disponibles. La reserva, los resultados guardados y la cola de entrega impiden repetir lecturas o traslados para generar el informe. El texto del aviso, del recibo de traslado y del informe se forma a partir de los hechos registrados.

### Seguimiento tras Ca2Web Boss

Para un seguimiento nuevo solicitado en el chat, el asistente puede indicar `activate_monitoring=true` al preparar el Encargo. Se requiere una fuente web de lectura con intervalo, destino en ese mismo chat, sin acciones ni método previo. El permiso queda asociado al trabajo y al chat. Si el trabajo ya estaba terminado, el asistente consulta las políticas y completa la programación autorizada mediante las herramientas ordinarias.

El backend comprueba la instancia, revisión, estado, origen de conversación, permisos, contrato y evidencia de dos lecturas. Solo con verificación completa y una lectura inequívoca vincula el método y solicita una política de preparación al controlador habitual. El recibo activo permite confirmar el seguimiento. Si la activación falla después de vincular, el método puede quedar guardado sin programación. Un reintento de entrega conserva el resultado y no sustituye políticas existentes ni reanuda pausas. Las preparaciones manuales e históricas no activan esta continuación.
