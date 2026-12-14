# Mapa de módulos

| Componente | Responsabilidad |
|---|---|
| gennie-configs | Ajustes generales, modos e integraciones |
| gennie-employees | Catálogo, nombre, avatar, configuración y permisos por empleado |
| gennie-live | Interacción hablada local y transporte de GPT Live |
| apps/dashboard | Servidor web en loopback con autenticación, resumen, historial, catálogos y ajustes |
| gennie-auth | Cuentas locales, edición de perfil, alta por el administrador y sesiones con SQLite compartida |
| gennie-config | Config/Secrets, .env y validación |
| gennie-db | Una conexión SQLite compartida, transacciones y migraciones verificadas |
| gennie-core | AppModule, AppState y Shutdown; independiente de apps/frontend |
| gennie-presence | Datos de historial, ConversationJournal, preparación de respuestas y narración; sin ventanas |
| gennie-transcription | Preferencias, atajo, micrófono, archivos de audio, descarga verificada y helpers Nemotron |
| gennie-telegram | Recepción HTTPS saliente de texto/adjuntos, catálogo privado de archivos, MCP contextual, usuarios aprobados, contexto por chat/tema y diario de entregas |
| gennie-proactivity | Decisiones bajo demanda con OpenAI directo y Jev por OpenRouter, sin rutinas automáticas |
| gennie-llm | Preferencias, worker de conversación, proceso Codex app-server, thread_id y cliente directo de OpenAI Responses |
| gennie-tts | Preferencias y worker de voz: Kokoro local o Inworld remoto; audio no persistido |
| gennie-tools | Captura local del escritorio por MCP y almacenamiento temporal privado. [Diseño](../decisions/desktop-capture.md) |
| gennie-mcp | Biblioteca MCP reutilizable, registro/contexto de cancelación y transporte privado sin datos de negocio |
| gennie-browser | Contexto Patchright persistente y proceso Node propios; apertura desde la API Rust y 24 herramientas MCP comparten el controlador; referencias, imágenes, HTTP de sesión, artifacts y recetas verificadas; diario SQLite de intentos web (D-044) |
| gennie-plugin-lab | Tareas, historial y catálogo del banco con SQLite independiente. Integra Codex CLI y la sesión aislada del Constructor de Gennie |
| gennie-plugin-lab-tui | Ejecutable de consola para el banco de plugins, sin bootstrap |
| gennie-ca2web | Instrucciones y contrato de análisis visual y comprobación de Ca2Web |
| gennie-plugins | Catálogo SQLite de funciones JavaScript, ejecución compartida por el asistente y Encargos, cola de Ca2Web Boss, delegación a Ca2Web y servidores MCP externos |
| gennie-assignments | Planes, propuestas, políticas, progreso de lecturas, presupuestos y cola durable de novedades y acciones delegadas |
| bootstrap / gennie_backend | Composición, API Rust, runtime serial y secuencia de cierre |
| gennie (binario) | Dashboard y entradas de helpers de audio/inferencia y MCP |

Cada encargo conserva una identidad de instancia independiente de su número y revisión. Los trabajos de preparación usan esa identidad para no confundirse con trabajos de encargos eliminados; los trabajos anteriores solo se asocian si coinciden el origen y el objetivo y su creación es posterior a la del encargo.

El grafo es acíclico; composición en bootstrap. Presence depende de llm para el trait público del diario, core y db. Bootstrap inyecta ese diario y conecta transcription, llm y tts. Los detalles de proveedor no entran en widgets. [Reglas de módulos](../rules/modules.md).

`gennie_llm::openai::Client` ofrece generación de texto independiente por `POST /v1/responses`. Cuando un módulo adopte el cliente, bootstrap puede construirlo con `Client::new(secrets.openai_api_key.as_deref())` e inyectarlo. El módulo llama a `generate_text(model, input, max_output_tokens)` desde su worker y recibe texto y uso de tokens si el proveedor lo informa. Cada solicitud envía `store: false`, con tiempos de espera de red y un límite de tamaño de respuesta. [Código](../../apps/llm/src/openai.rs) · [Referencia de Responses](https://developers.openai.com/api/reference/resources/responses/methods/create).

Presence mantiene las migraciones históricas y catálogo `presence_conversations`, `presence_current_conversation`, `presence_history`; no borrar tablas de apariencia ni alterar checksums por retirar su interfaz. Bootstrap posee `modules`; cada app conserva sus preferencias. Kernel no posee tablas de producto.

El dashboard ejecuta operaciones asíncronas de `bootstrap/src/api.rs` y lee el estado publicado. `runtime.rs` posee controladores y workers, y cierra recursos antes de SQLite.

Dictado envía frases finalizadas al modo de conversación de llm. La selección de historial es de lectura y no reactiva un hilo. Renombrar/eliminar son locales; Codex conserva sus hilos. La narración local lee las respuestas al dictado de Live. Telegram sintetiza y entrega notas de voz para las respuestas a audios. Ambos usan la cola acotada de TTS, con audio transitorio. [Historial](../decisions/chat-history.md), [conversación](../decisions/llm-conversation.md), [voz](../decisions/tts.md).

La interfaz flotante y el escritorio y sus sondas visuales se retiraron. La documentación de esa etapa registra evidencia histórica.

Encargos separa objetivo, referencia de método y autorización. Bootstrap inyecta un proveedor del catálogo web a Store; la resolución técnica es calculada, sin dependencia de crates entre assignments/browser ni modificaciones a permisos. Plugins expone sus hitos persistidos también en la ficha.

Encargos posee el contrato de observación y las tablas de progreso, novedades y cola (0011). Bootstrap adapta las lecturas web y MCP al contrato. El Runner confirma el avance de la observación y sus novedades junto al intento. La valoración del Guía y las entregas se procesan en un worker separado que termina antes de cerrar SQLite. [Lecturas durables](../decisions/assignment-execution.md#referencia-cursor-y-cola).




Presence posee también citas y estabilidad de IDs de mensajes (0013). LLM recibe su contenido validado mediante el diario existente; bootstrap transmite IDs y compone API/worker sin añadir dependencias inversas. El prompt citado pertenece a la entrada actual y no hidrata historiales ajenos. Flutter reutiliza MessageQuote para cita persistida y borrador y navega al original mediante páginas locales.




Presence posee la evidencia de llamadas por turno y mensaje (0015), su deduplicación/asociación transaccional y recuperación de pendientes. LLM traduce eventos del proveedor a metadatos acotados mediante ConversationJournal. Browser aporta el nombre publicado junto con identidad/función en su resultado estructurado; no escribe historial. Bootstrap traduce datos a DTO FRB y Flutter los presenta bajo el mensaje. No hay almacén de cuerpos de herramientas, conexión SQLite adicional ni datos nuevos en kernel. Sesiones técnicas y títulos efímeros quedan fuera de esta evidencia conversacional.


Browser posee el contrato y validación previa de parámetros de funciones web; conserva recetas anteriores y amplía descriptores sin migración SQL. El esquema de herramientas de browser también sirve al constructor. LLM usa esos metadatos para pedir datos faltantes en su conversación; no registra Encargos para cada uso puntual. La TUI presenta/valida el formulario del catálogo existente; no sustituye la validación del ejecutor ni resuelve identidades de servicios por su cuenta. El backend de fuentes MCP externas ya define configuración/lifecycle y catálogo/permisos (D-028); su gestión visual está integrada en Plugins y el recorrido nativo stdio tiene descubrimiento/permisos, validación, resultado perdido y revisión sin reenvío sobre datos ficticios; ver [cierre funcional](../verification/functional-closeout.md).


Plugins posee mcp_source/mcp_store/external_mcp: especificación validada, tabla 0006, permisos, catálogos y lifecycle. LLM expone mcp_client como adaptador de protocolo sin inferencia, reutilizando el arranque IPC con perfil propio y sin cuenta de ChatGPT enlazada. El hilo técnico es un recurso de transporte, no un bot/helper/guía. Bootstrap conserva plugin_request JSON y registra los dos callbacks de catálogo/ejecución para el bot. Kernel y su transporte local no adquieren datos de fuentes externas; el grafo permanece acíclico.

D-039 separa la lectura de permisos persistidos del bot de la existencia del worker LLM: bootstrap usa architects::runtime_settings para MCP manual. El constructor mantiene su requisito propio de LLM activo; no hay dependencias, tablas o preferencias nuevas.

D-041 compone los proxies MCP del bot con Plugins/LLM activos, sin exigir browser o assignments. Solo las herramientas web/de construcción conservan la condición de browser; el propietario de configuración/ejecución/diario no cambia.

Plugins posee además plugin_mcp_attempts (0007): reserva previa al efecto, recuperación conservadora y revisión humana con cambio de revisión. El gate de lifecycle espera escrituras finales tras cancelar transportes. La TUI consulta estos metadatos por la API JSON existente; no añade SQL o lógica de proveedor a widgets ni herramientas de autoaprobación al modelo.





D-032: Assignments posee outbox de resultados explícitos, LLM un inbox separado de los trabajos del helper y Presence la referencia de ejecución del mensaje. Bootstrap adapta los hechos al bot; el worker serial existente redacta o conserva fallback fijo, sin herramientas. Fuente y recibo confirman antes del ACK, mensaje y recibo final juntos. No hay arquitecto ficticio para el ejecutor ni SQL entre propietarios. La vista de intento se comparte entre chat y ficha por FRB.

D-033: Presence posee recibos/cola de contexto por mensaje; el diario inyectado reserva entrada/cita/avisos en una transacción. LLM posee los datos tipados y el adaptador de thread/inject_items, sin importar Presence ni consultar sus tablas. ACK local antes del turno explícito, recuperación conservadora sin repetir cuerpos. Assignments conserva la consulta de resultados y comprueba consentimiento/origen para su herramienta de lectura. No se amplía AppState ni se cambia FRB, Dart, procesos o grafo de dependencias.

D-034: Proactivity prepara una consulta con su configuración capturada; bootstrap adapta Guide/permiso para el worker de bot. Assignments posee opción contextual, contexto de política, consulta de actividad y retirada local; LLM posee recibos/consejo/decisión y solo el bot puede emitir mensajes. Orden opcional de lifecycle proactivity→llm, sin import entre esos crates o activar módulos. Entrega lista revalida permiso sin preparar modelo; contexto/errores/datos nunca cruzan SQL de propietario. FRB mantiene su forma y no se crean workers o AppModules.

Encargos v1 reserva las novedades semánticas en su worker de seguimiento. Bootstrap ofrece a Proactivity las opciones permitidas y adapta la entrega al buzón de LLM. Las plantillas conservan su ruta local y los escalamientos usan el turno aislado del bot con el chat de origen. [Decisiones sobre novedades](../decisions/proactivity.md#decisiones-sobre-novedades).

D-035: Presence posee la lectura acotada de la última entrada real del usuario de la sesión activa; bootstrap adapta origen/intervención de la invocación MCP. Assignments posee versiones, extractos de auditoría, propuestas y aplicación humana, sin importar Presence/LLM. Refinar no hereda guía ni ejecuta; no cambia FRB ni crea workers.

D-042: Presence posee build_messages y su SQL de atribución; LLM define BotMessage junto a Origin. Bootstrap implementa BuildJournal::messages y Plugins proyecta bot_presentation en la API JSON de trabajos. La TUI presenta esa sección o estados fijos; no el informe técnico del helper. Sin migración, nuevo worker, dependencia inversa o activación de modelos durante lectura. Ver [mensajes del constructor](../decisions/builder-messages.md).

D-043: kernel/mcp ofrece with_content junto a with_image, sin importar apps. Plugins adapta la salida para el bot con bloques nativos y error original; la API humana mantiene el JSON original y el diario no cambia. La compactación conserva texto no redundante; no se incorpora un cliente de recursos. Ver [contenido MCP](../decisions/native-mcp-content.md).

D-044: Browser posee attempts/web_execution y browser_web_attempts (0001), con Database compartida inyectada por bootstrap. Preflight Node no ejecuta; Controller confirma reserva antes de IO y cierre después, conservando incertidumbre ante fallo. Plugins expone lectura/revisión humana mediante el JSON existente y observa la revisión del dueño. Flutter reutiliza la revisión MCP, sin SQL o nueva API Rust tipada. Encargos conserva referencias web/MCP sin cuerpos privados. Ver [diario web](../decisions/web-attempts.md).

D-045: kernel/mcp observa EOF con un lector por conexión unido y el helper multiplexa entrada/socket/salida. LLM acepta contexto en su cliente MCP sin inferencia; Plugins lo enlaza bajo mutex. Browser combina consumidor/cierre propio, retira el runtime con IO incierto y conserva su diario. Bootstrap/constructor registran variantes contextuales; no hay tablas, workers de negocio o API Rust nuevos. Tool tradicional no se vuelve preemptible por conversión. Ver [cancelación de transportes](../decisions/transport-cancellation.md).

D-047 añade llm::turn como módulo interno y una petición Rust stop_response por identidad. Bootstrap filtra eventos y detiene narración propia; Presence confirma el fragmento sellado y su estado en 0019; La TUI integra el control en el compositor actual. El cierre de módulo sigue drenando el worker antes de SQLite. Sin nuevo AppModule ni cambios en la barra general. Ver [Detener respuesta](../decisions/chat-cancellation.md).

El seguimiento v1 conserva en Assignments el progreso por fuente, la evaluación reservada, los límites de inferencia y el recibo del trabajo delegado. Bootstrap enlaza el contrato de lectura de Plugins, las decisiones de Proactivity y el turno aislado de LLM. Plugins valida el contrato y conserva el recibo de la función externa. El Guía selecciona por referencia y el ejecutor recupera los parámetros aprobados de la revisión vigente. [Seguimiento y acciones](../decisions/assignment-execution.md#seguimiento-con-contrato-v1)
