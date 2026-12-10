# Navegador persistente de Gennie — D-026

## Diagnóstico de pasos

El constructor puede mirar la pantalla actual con `browser_screenshot` desde el inicio de la exploración y consultar el historial de su propia construcción con `plugin_build_screenshots`. Puede recuperar una captura registrada tanto de un paso completado como de un fallo, incluso si la pestaña de la prueba ya se cerró. La herramienta filtra por trabajo y puede identificar el intento exacto. Entrega una imagen MCP por selección, con metadatos del paso y sin exponer la ruta local.

Una ejecución de candidato adjunta automáticamente un JPEG a la respuesta MCP si falla. `screenshot:"on_result"` incluye también el resultado correcto y `screenshot:"off"` desactiva el adjunto puntual. Se retiene únicamente la última pestaña propia pertinente hasta conocer el resultado. Si la receta no dispone de una página o falla la captura, se conserva el diagnóstico disponible.

Si una prueba del constructor falla en una página HTTP(S) en modo visible, Gennie deja esa pestaña al frente para inspección y guarda el JPEG disponible. La pestaña queda fuera de las consultas de otras recetas y el host aborta sus solicitudes posteriores. Los éxitos y cancelaciones cierran sus propias pestañas como antes. Gennie conserva una sola pestaña de fallo visible y reemplaza la anterior cuando otro fallo deja una vista disponible. En segundo plano se conserva la evidencia disponible y se cierra la pestaña.

Al activarlo en Ajustes, el worker registra las operaciones de exploración y las llamadas de interacción y observación instrumentadas en las recetas: paso, fecha, resultado y código, con referencia al intento cuando existe. Guarda hasta 120 pasos en `browser/debug`. Las capturas JPEG se toman de la pestaña de trabajo, con campos editables enmascarados. El texto visible de la página puede aparecer en la imagen. El registro no guarda URLs, parámetros, selectores ni mensajes libres de Playwright.

Las ejecuciones y verificaciones con un intento reservado conservan además un registro por fallo en `browser/debug-failures`, incluso con la traza continua apagada. Antes de cerrar la pestaña, el worker guarda el JPEG si está disponible, la dirección actual y hasta cuatro direcciones recientes, revisión, duración, fase, posición de la receta, plazo y estado visible del documento cuando se pueden obtener. Resume las solicitudes bloqueadas sin cuerpos ni cabeceras. La evidencia vive en el perfil local con los mismos permisos que las capturas y un límite independiente de 120 fallos. Las direcciones HTTP(S) se muestran en el dashboard autenticado y se omiten de los metadatos MCP. El worker descarta direcciones con credenciales embebidas y suprime parámetros comunes de autenticación. Una receta sin pestaña puede aportar solo metadatos. La pérdida del proceso puede dejar únicamente el diagnóstico del diario.

Los JPG y metadatos tienen permisos 0600 bajo directorios 0700. Una captura que falla o excede 512 KiB deja el paso registrado. Cuando se reutiliza la última captura anterior al fallo se indica explícitamente. El diagnóstico añade tiempo a cada paso y no repite operaciones. Un fallo completo del proceso puede dejar solo los pasos que ya se habían guardado.

Las pestañas de exploración del constructor tienen un diario local independiente en `browser/debug-lifecycle` de hasta 120 eventos, aunque la captura continua esté apagada. Registra apertura, solicitud de cierre del host, cierre observado, fallo de Chromium y cierre de la sesión del navegador. Los IDs de pestaña y sesión permiten correlacionar eventos. Se conserva la última URL HTTP(S) filtrada para el dashboard autenticado. Un cierre observado sin causa conserva ese estado. La coincidencia temporal con el cierre de una sesión aporta evidencia, pero no identifica quién inició el cierre. Un proceso terminado sin emitir eventos puede dejar solo la apertura.

El diagnóstico omite capturas de `about:blank` y conserva el estado del paso. Gmail analiza el HTML de impresión en una pestaña auxiliar sin renderizar el correo. Sus lecturas pueden devolver texto correcto sin foto. La captura puntual informa que la imagen no está disponible cuando esa es la única pestaña de la prueba.

Una cuenta de administrador del dashboard permite revisar la secuencia y filtrar errores. La ficha de Plugins filtra por plugin o trabajo, selecciona el fallo disponible si espera revisar ese intento y se actualiza aproximadamente cada segundo. El worker registra el paso en curso antes de invocarlo y actualiza ese mismo registro al terminar. Mientras espera, la ficha puede mostrar la última captura disponible, identificada como anterior. `browser_debug_steps` conserva el ámbito de la conversación original, incluidos sus trabajos de construcción vinculados. Si se pide una imagen por Telegram, el bot adjunta ese JPG con el código del fallo mediante la ruta y el recibo de adjuntos existentes. El diagnóstico no envía capturas automáticamente.

## Requisito y alcance

Un navegador dedicado que pueda abrir el usuario desde la barra superior del dashboard para iniciar sesión y preparar sitios. La ventana visible y las operaciones en segundo plano usan el mismo perfil persistente de Gennie. El constructor trabaja con el navegador visible y reserva sus propias pestañas. No se incorporan conectores de IA ni un servidor HTTP/CDP.

`apps/browser` posee Controller, proceso Node y contexto Chromium. Bootstrap inyecta el mismo controlador en el runtime, las herramientas MCP y el módulo de lifecycle. El dashboard envía el comando `open_browser` a su servidor local. Arrancar el módulo no abre ventanas, instala paquetes ni accede al perfil. El navegador se abre únicamente por acción explícita; repetir apertura trae al frente la pestaña seleccionada. Cerrar manualmente Chromium permite abrirlo de nuevo con el mismo perfil. Dos instancias de Gennie no pueden compartirlo simultáneamente: Chromium conserva su exclusión y el error se presenta sin cambiar a un perfil temporal.

## Datos locales

### Identidad Gennie Web

El nombre visible del navegador en macOS es **Gennie Web** (`com.gennie.web`), con un globo de trazo blanco sobre el mismo fondo oscuro de Gennie. SVG fuente y PNG/ICNS en `apps/browser/assets`; el botón del dashboard comparte el motivo de globo y usa «Abrir Gennie Web».

`scripts/brand_browser.py` prepara una copia privada versionada en `runtime-patchright-1.64.2/Gennie Web.app`, partiendo del Chromium instalado por Patchright. Usa clonación APFS cuando está disponible, modifica solo identidad/icono del paquete y nombres localizados, conserva copyright/licencias y firma local ad hoc. No toca el navegador descargado original ni el perfil. La firma se verifica antes de colocar el bundle; una marca de versión/icono permite reutilizarlo. Actualizar un bundle abierto requiere cerrar solo ese navegador. Patchright recibe explícitamente su ejecutable, sin fallback silencioso al navegador original. Los nombres de binarios, framework y textos internos de Chromium permanecen; no es una compilación propia del motor ni una distribución notarizada.

La preparación estándar con `scripts/setup_browser.sh` incluye este paso. Requiere Python 3 y herramientas macOS de copia/firma, sin paquetes Python adicionales. Los iconos raster se generan desde el SVG con `rsvg-convert` e `iconutil` al modificar el diseño; los artefactos finales se versionan y no requieren ese renderer durante instalación.

Verificación histórica con Playwright, anterior a Patchright, el 26 de octubre: `NSRunningApplication` devuelve nombre Gennie Web y bundle `com.gennie.web` para el navegador real, y su icono del sistema corresponde al globo. La sonda de cookies/localStorage pasó usando el bundle personalizado; preparación repetida valida y reutiliza el paquete firmado. Compilación release/firma y prueba del botón correctas. Se reabrió únicamente el navegador conservando la ruta del perfil; no se reinició Gennie.

- Perfil fijo: `~/Library/Application Support/Gennie/browser/profile`.
- Runtime versionado: `browser/runtime-patchright-1.64.2`, patchright y patchright-core exactos, npm lock con integridad. `node` enlaza al ejecutable local preparado; no depende del PATH del runner. Node debe seguir instalado en esa ubicación.
- Navegadores descargables: `browser/browsers`, separados del perfil y de los datos de SQLite. Directorios privados 0700.

El ejecutable Rust entrega el worker JavaScript embebido a Node en fragmentos UTF-8 acotados para respetar el límite por argumento de Linux. Node reconstruye el módulo y conserva stdio para el protocolo del navegador. En un despliegue Linux, la apertura visible requiere que el proceso de Gennie herede el acceso a la sesión gráfica de su usuario. El navegador se abre en esa pantalla aunque se pulse el botón desde una terminal SSH.

El contexto usa `launchPersistentContext`, modo visible por apertura manual o headless bajo demanda por el chat y plugins ([D-027](web-plugins.md)), restauración de última sesión en apertura manual y tamaño inicial visible solicitado de 1280 × 800 puntos mediante Chromium, sin modo de pantalla completa. Al traer al frente una ventana ya abierta no cambia su tamaño; Chromium y el sistema pueden ajustar la geometría a la pantalla. Activa el sandbox de Chromium y conserva la advertencia self-XSS de DevTools. Mantiene el almacén de credenciales predeterminado del controlador; no debe usarse como gestor de contraseñas. Conserva cookies y almacenamiento de sitios según Chromium; no promete que una cuenta permanezca autenticada indefinidamente. Caducidad, cierre de sesión remoto y políticas del sitio siguen aplicándose. `sessionStorage` y otras estructuras efímeras conservan su semántica de navegador; no se exportan cookies, contraseñas ni tokens al historial o logs. No se sincroniza con otro dispositivo ni existe un borrado automático del perfil.

Al iniciar o reanudar una construcción, el constructor reutiliza la ventana visible o abre una cuando llega a la pestaña de trabajo. Si ya hay un contexto headless ocupado, el controlador rechaza el cambio de modo mientras esté ocupado. Las llamadas aisladas que coinciden con una pestaña visible del constructor usan ese contexto sin apropiarse de sus pestañas. El flujo de restauración de sesión sigue disponible para las operaciones en segundo plano que suspenden una ventana visible. La transición rechaza descargas, acciones o diálogos pendientes; no conserva formularios sin guardar ni garantiza sesiones remotas. Las pruebas con perfiles temporales y Chromium real conservaron cookies, pestañas e historial, y recuperaron una transición interrumpida; no prueban todas las sesiones o sitios. El host atribuye las herramientas generales al hilo del turno; el worker reserva sus pestañas, filtra las referencias a páginas, la red y las descargas por ámbito, y solicita liberarlas al terminar el turno. La transición conserva temporalmente los archivos de sesión del perfil, evita cargar las pestañas visibles en headless y restaura la sesión visible, incluidas las entradas de historial probadas. Antes de cerrar la ventana escribe una reserva privada en el perfil; si el proceso termina inesperadamente, el siguiente gestor comprueba que el dueño anterior ya no existe y recupera la sesión antes de atender nuevas operaciones. Se rechaza la transición si hay pestañas con URL no restaurable o no se puede respaldar la sesión. No se garantiza conservar formularios sin guardar ni sessionStorage. Las peticiones se identifican por IPC: se serializan dentro de cada ámbito y pueden ejecutarse simultáneamente en ámbitos diferentes. Tras liberar el último ámbito espera 1,5 s antes de restaurar la ventana, para reutilizar el proceso headless si llega otra tarea inmediata; un fallo de restauración se comunica al coordinador. Si una navegación, descarga o diálogo sigue pendiente, el cierre del ámbito o de la pestaña del constructor se aplaza y se comprueba de nuevo, sin cerrar el proceso compartido. Un temporizador de diez minutos desde la última operación cierra el contexto headless si no hay tareas del constructor, descargas, acciones ni diálogos pendientes; mientras existan, vuelve a comprobar. El worker Node permanece disponible y la próxima solicitud puede iniciar Chromium de nuevo. Ver [D-027](web-plugins.md).

Patchright sustituye el controlador Playwright para reducir algunas señales de automatización; no garantiza el acceso a Google ni a ningún sitio. Conserva la ruta del perfil, pero la autenticación y compatibilidad reales deben verificarse por separado. El runtime anterior queda intacto.

## Control y cierre

### Preferencia por la API y proactividad

Gennie recibe en developerInstructions un inventario calculado con los nombres de herramientas realmente registrados y los permisos vigentes: navegador por API disponible, herramientas concretas, control del ordenador permitido y red de comandos desactivada. Se incluye al crear, reanudar y crear otro chat; el descubrimiento MCP completo sigue siendo requisito de conexión. No habilita permisos nuevos ni reemplaza el texto del usuario. La evidencia actual prevalece sobre negaciones antiguas del historial.

Si se pide abrir algo en Gennie Web, la primera vía es MCP/Playwright. Para investigación general puede empezar por búsqueda web o lectura directa; ante acceso denegado o contenido insuficiente, intenta el navegador propio sin esperar otra orden del usuario. Secuencia: consultar pestañas, abrir si hace falta, navegar y leer snapshot. La navegación informa además del status HTTP. Si esa vía falla por una causa comprobada y aún hay una alternativa pertinente, puede usar Safari u otro navegador mediante las herramientas de ordenador existentes y permisos activos. No equipara abrir la URL con leerla, no inventa Computer Use instalado y no elude un permiso desactivado. Las lecturas dentro del objetivo aceptado no necesitan confirmaciones repetidas; envíos/cambios externos conservan el alcance autorizado. Solicitar texto/captura queda después de agotar las alternativas pertinentes y permitidas.

Diagnóstico del 26 de octubre: la instancia abierta ya publicaba seis herramientas browser_* y respondió a browser_snapshot con open=true, sin control del ordenador. La sonda optativa de decisión real falló con las instrucciones anteriores (cero llamadas al navegador y abandono tras búsqueda) y pasó con la política/inventario nuevos: snapshot → open → navigate → snapshot, devolviendo el dato observado en una página simulada. Es una muestra real de elección de herramientas, sin acceso a cuentas ni prueba de Safari; no garantiza todas las decisiones del modelo. Los cambios requieren cargar la biblioteca recompilada y una sesión con las instrucciones vigentes; no se reinició la instancia del usuario.

Fuentes del protocolo: [MCP en Codex](https://learn.chatgpt.com/docs/extend/mcp) y [App Server](https://learn.chatgpt.com/docs/app-server), consultadas el 26 de octubre de 2026. El registro de herramientas, las instrucciones de servidor y developerInstructions orientan al modelo; no ejecutan automáticamente una navegación por sí solos.

### Catálogo ampliado (24 herramientas)

Todas siguen dentro del MCP local `gennie`, junto con `assignments_*`. No se añadió un servidor Playwright independiente ni un puerto de producto.

| Herramientas | Función |
|---|---|
| browser_open, browser_snapshot, browser_navigate | Pestañas del ámbito del chat, frames/árbol accesible y navegación con status HTTP |
| browser_tabs | Listar, crear, seleccionar y cerrar pestañas observadas |
| browser_history | Atrás, adelante y recarga |
| browser_find, browser_read | Buscar texto y extraer texto/artículo/enlaces/tablas de un elemento/frame |
| browser_wait_for | Esperar elemento o texto visible/oculto, URL o carga; hasta 8 s |
| browser_click, browser_fill, browser_press | Interacción con elementos observados |
| browser_hover, browser_scroll | Desplegar contenido y desplazarse por API |
| browser_select_option, browser_check | Selects por valor/etiqueta y casillas/radios |
| browser_dialog | Consultar, aceptar y descartar alert/confirm/prompt pendientes |
| browser_screenshot | JPEG de viewport, página completa o elemento; imagen MCP y archivo local |
| browser_request | HTTP GET/HEAD con cookie jar del contexto; sin extracción de cookies ni headers sensibles |
| browser_download, browser_upload | Gestionar descargas persistidas y adjuntar archivos locales elegidos para la tarea |
| browser_pdf | Exportar la página a PDF sin diálogo de impresión del sistema |
| browser_network | Descubrimiento temporal de metadatos de red por origen |
| browser_plugins, browser_plugin_run | Recetas web versionadas y ejecución/verificación HTTP/DOM; ver D-027 |

Snapshot identifica hasta 200 elementos visibles de hasta 16 frames y devuelve referencias asociadas a handles concretos; conserva selectores como alternativa explícita. Cada snapshot/find y cada acción invalida las referencias anteriores. Antes de usar una referencia se comprueba conexión e identidad del elemento; ante referencia caducada se exige observar de nuevo. No hay JavaScript arbitrario suministrado por el modelo. Find también localiza texto que no estaba entre los primeros targets del snapshot. La lectura y las respuestas se acotan para no volcar páginas ilimitadas al modelo.

Las acciones devuelven `needs_snapshot`. Si un diálogo interrumpe una acción, se conserva su promesa y se devuelve `modal`/`action_pending`; aceptar o descartar drena la acción anterior y comunica incertidumbre si no se confirmó. No se repite el click que abrió el diálogo. El selector de archivos se resuelve con `browser_upload`, incluido `files=[]` para cancelarlo.

### Archivos, sesión y permisos

Capturas, PDF y descargas se guardan en `~/Library/Application Support/Gennie/browser/artifacts`, con directorio 0700 y archivos 0600, nombres generados sin sobrescribir archivos elegidos por el usuario. Son resultados persistentes; no se borran al cerrar el contexto. Las descargas se copian a un archivo parcial propio y se renombran al completar; se retienen/observan sus tareas y se cancelan las pendientes al cerrar. `download wait` admite esperar la primera descarga sin conocer aún su ID y consulta explícita por ID en las siguientes.

Upload acepta hasta 8 archivos regulares de 25 MiB cada uno, con rutas absolutas resueltas. Adjuntar archivos requiere el permiso vigente de lectura; cancelar/vaciar una selección no requiere leer archivos. El asistente solo adjunta archivos elegidos por el usuario para esa tarea, pues cambiar el campo puede iniciar una carga del sitio. Las demás herramientas requieren control de apps/comandos; el botón de apertura manual sigue siendo independiente. No se amplían permisos.

`browser_request` admite GET/HEAD, usa `context.request`, sigue hasta cinco redirecciones, entrega status/tipo/cuerpo de texto acotado y libera cada respuesta. Comparte cookies con el contexto, pero no incorpora automáticamente tokens de localStorage ni garantiza acceso a APIs privadas. No devuelve headers de autenticación o Set-Cookie. Para otros tipos binarios se informa del tipo sin volcar el cuerpo. La respuesta textual se limita a 20.000 caracteres; recursos de más de 8 MiB se rechazan tras recibirlos. La captura JPEG se limita a 2 MiB y el PDF a 32 MiB; no se promete un límite de descarga de red previo a recibir esos bytes.

### Transporte, plazos y cierre

IPC JSON por stdin/stdout: peticiones de 128 KiB y respuestas de hasta 4 MiB. El transporte MCP común admite contenido `image` además del JSON de negocio, sin duplicar el base64 en structuredContent. El sobre interno `__gennie_mcp_output_v1` queda reservado a resultados multimodales construidos por herramientas propias. Encargos mantiene su contrato JSON. Los sockets aceptados se fijan explícitamente en modo bloqueante con timeout: en macOS podían heredar O_NONBLOCK y truncar una imagen a los primeros 8 KiB. La prueba del helper stdio conserva una imagen de 200.000 caracteres.

Un resultado JSON podía caber en el IPC del navegador y exceder el límite MCP al duplicarse como texto y structuredContent; antes se cerraba el socket sin entregar respuesta. El transporte ahora evita esa duplicación cuando hace falta, conservando todos los datos estructurados y los bloques de imagen. Si el sobre sigue superando el límite, devuelve un error explícito response_too_large sin datos parciales ni cierre del canal; la operación pudo completarse y debe comprobarse antes de repetirla. No se aumentan los límites de memoria ni se promete que cualquier resultado quepa en una sola respuesta.

Peticiones identificadas por IPC y ordenadas por ámbito, con concurrencia entre ámbitos; una cancelación deja de esperar su respuesta sin atribuirla a otra llamada y no garantiza deshacer efectos ya iniciados. Las ejecuciones de recetas y las mutaciones de catálogo conservan su exclusión y diario. La eliminación humana de plugins conserva el rechazo inmediato si hay trabajo activo. No hay reintentos automáticos. Plazos del controlador: acciones 6 s, navegación 8 s, arranque 9 s; espera IPC 12 s (15 min para ejecución de plugin con arranque frío). Esperas/descargas acotadas a 8 s por petición. Snapshot tiene presupuesto de exploración y conserva truncado explícito; no equivale a leer toda página. Timeout comunica resultado incierto, sin registrar excepciones/URLs. Cierre: EOF, cancelación de descargas pendientes, `context.close()` y drenaje de tareas propias, con hasta 5 s para terminar; último recurso kill/wait del grupo propio y error de escritura final no confirmada. Los hijos de Chromium los administra Patchright y el lector se une antes de finalizar. El perfil y los artifacts completados se conservan; el cierre global ocurre antes de SQLite.

Fuentes públicas verificadas: [Locator](https://playwright.dev/docs/api/class-locator), [APIRequestContext](https://playwright.dev/docs/api/class-apirequestcontext), [Download](https://playwright.dev/docs/api/class-download) y [diálogos](https://playwright.dev/docs/dialogs). El controlador actual usa Patchright 1.64.2, compatible con la API Playwright; ver [dependencias](dependencies.md).


## Preparación y uso

Al iniciar una sesión del navegador se muestra `https://gennie.io/`. Reutiliza su pestaña si se restauró, sustituye una pestaña vacía o crea una nueva conservando las demás. Pulsar Abrir con el navegador ya abierto solo lo trae al frente; no interrumpe la navegación actual. Cookies y perfil permanecen. Si la página no carga, se informa que el navegador está abierto y se puede recargar manualmente; no se reinicia ni se cambia de perfil.

Chromium puede restaurar una ventana pequeña ignorando `--window-size`. Una extensión local propia, cargada solo en modo visible y sin permisos de sitios ni lectura de pestañas, revisa las ventanas normales durante el arranque y amplía las que midan menos de 1000 × 700 a 1280 × 800, sujeto a los límites del escritorio. No reconstruye la sesión ni altera ventanas maximizadas. El perfil conserva la restauración nativa y el historial. La sonda aislada `node scripts/probes/browser_window.mjs` verificó una ventana inicial de 500 × 375, dos pestañas, navegación Atrás y regreso de segundo plano; no verifica perfiles personales ni varias pantallas.

Con la ventana visible, la extensión abre las pestañas de exploración, pruebas de plugins y operaciones aisladas sin activarlas. Una pestaña de prueba fallida queda disponible para inspección sin tomar el foco. La apertura manual de Gennie Web y la selección manual de pestañas pueden traerlas al frente. El sistema operativo decide el foco inicial cuando Chromium abre una ventana nueva.

Ejecutar `./scripts/setup_browser.sh` con Node >=20 instalado. Usa `npm ci --ignore-scripts` e instala Chromium mediante Patchright; no inicia el navegador ni altera el perfil. La instalación es explícita y externa al build: tanto desarrollo como release usan el runtime local del usuario; empaquetar una distribución autónoma de Node/Chromium queda fuera de este cambio.

`node scripts/open_browser.mjs` permite abrir el navegador dedicado sin reiniciar Gennie. Ese proceso termina al cerrar su navegador. Debe cerrarse antes de que otra instancia tome el perfil; no hay control cruzado entre procesos independientes. En el dashboard, el tooltip de «Abrir Gennie Web» indica que la ventana se abre en el equipo donde se ejecuta Gennie. Mientras abre, el botón muestra progreso y bloquea pulsaciones repetidas. El dashboard muestra el error si falla la apertura.

## Verificación

La sonda `node scripts/probes/browser_background.mjs` abre un Chromium visible aislado y servidor local efímero: comprobó transición a headless, cookie persistente, rechazo con pestaña de trabajo activa y retorno a visible. No prueba sesión de Google ni interacción en la instancia del usuario.


Con Patchright 1.64.2: preparación del runtime y firma local correctas; sonda headless con perfil temporal conservó cookie persistente y localStorage al reabrir; sonda local de capacidades pasó 71 operaciones y sonda de recetas pasó 32 comprobaciones. Cinco tests Rust del módulo y nueve tests Node de recetas pasaron. No se abrió el perfil real, no se recompiló ni reinició el escritorio y no se verificó el inicio de sesión en Google.


`node scripts/probes/browser_persistence.mjs` crea un perfil temporal y comprueba cookies persistentes/localStorage tras cerrar, abrir desde el helper real y reabrir Chromium. Registra por separado si Chromium restaura la cookie de sesión. Comprueba apertura repetida, rechazo de `file:` y salida limpia del helper. No usa cuentas personales ni demuestra autenticación en un sitio concreto.

Tests Rust: módulo desactivado, petición concurrente, runtime ausente y validación MCP sin crear procesos. Widgets: ubicación junto al menú a 640 × 420, progreso/bloqueo, recuperación tras error y aviso visible. Compilación/análisis no sustituyen una comprobación física del botón en una instancia recompilada.

Verificación histórica con Playwright del 26 de octubre, antes de ampliar el catálogo: sonda real correcta con sandbox activado (incluida cookie de sesión), 20 tests Rust de browser/bootstrap y 21 widgets de escritorio correctos, análisis Dart sin incidencias, Clippy de browser/bootstrap con warnings denegados, invariantes y formato correctos. Paquete macOS release compilado y firma local verificada. Navegador dedicado abierto mediante el lanzador manual y perfil fijo; instancia del escritorio no reiniciada por petición del usuario. Pendientes la pulsación real del botón en la nueva versión, descubrimiento de estas herramientas en una sesión Codex real y autenticación en sitios concretos.

Fuentes: [contexto persistente](https://playwright.dev/docs/api/class-browsertype#browser-type-launch-persistent-context), [perfiles y estado](https://playwright.dev/mcp/configuration/user-profile). Dependencias y límites en [dependencies](dependencies.md).

## Evidencia histórica con Playwright de la ampliación — 26 de octubre de 2026

La sonda real de capacidades pasó 71 operaciones con Chromium headless, un sitio local temporal y perfil independiente: incluyó frames/referencias, formularios, esperas, pestañas/historial, diálogos, subida/vaciado, descarga completa y cancelación en curso, capturas de viewport/página completa/elemento, PDF y HTTP con cookies compartidas/status 403. La sonda independiente por stdio conservó cookies/localStorage tras cerrar y reabrir el helper. El app-server Codex instalado descubrió las 21 herramientas con CODEX_HOME vacío y sin inferencia. El test del puente stdio preservó 200.000 caracteres de imagen y el JSON de datos por separado.

El workspace Rust, Clippy, formato y comprobación del diff pasaron. `./scripts/build.sh` produjo el paquete macOS release con firma local ad hoc; no se instaló ni abrió. Estas pruebas no usan cuentas personales ni prueban decisiones del modelo con todo el catálogo, sesiones en sitios privados o interacción física en Safari. No se reinició la instancia del usuario; para cargar el catálogo ampliado y el helper nuevo hace falta arrancar la versión recompilada.

## Cierre cooperativo — 9 de noviembre de 2026

El worker concede hasta 30 segundos al cierre del contexto de Chromium y el host espera hasta 35 segundos antes de terminarlo forzadamente. El cambio evita declarar fallido un cierre normal observado de aproximadamente 10,8 segundos, superior a los límites previos de 3,5 y 5 segundos. Un cierre forzado o con error sigue comunicándose sin afirmar que el perfil quedó guardado. La reproducción aislada y el flujo real posterior están documentados en [canal bot-constructor](../verification/canal-bot-constructor.md).
