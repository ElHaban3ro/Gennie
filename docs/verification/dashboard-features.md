# Inventario funcional del dashboard de Gennie

Alcance del rediseño del 11 de diciembre de 2026. La referencia anterior es `405f895adbf8e8ba1b0bfb7efd513336a53c3081`. La [interfaz React](../../apps/dashboard/web/src) contiene el acceso y ocho secciones. Siete son comunes y **Usuarios** requiere administración. La aplicación de voz de Telegram y la TUI del banco de plugins tienen sus propias interfaces. Este inventario cubre los controles que ofrece el dashboard para esos servicios.

## Cómo comprobar la conservación

La comparación estática toma las declaraciones JSX de las pantallas, los identificadores de campos y los nombres de acciones de cliente, incluidos subcomandos y operaciones elegidas condicionalmente. Se excluyen las implementaciones internas de los componentes visuales reutilizables. Una fila, un menú o un formulario pueden generar muchas instancias. Las cifras cuentan referencias de código, sin asignar una función independiente a cada botón.

| Referencia | Antes | Después |
| --- | ---: | ---: |
| Ubicaciones de controles, menús, etiquetas y contenedores de interacción | 291 | 302 |
| Firmas distintas de campos, etiquetas y pestañas | 120 | 120 |
| Nombres distintos de operaciones y suboperaciones | 76 | 76 |
| Formularios HTML | 13 | 13 |
| Declaraciones de diálogo, además de la búsqueda global | 13 | 13 |
| Selectores, áreas de texto y controles de casilla reutilizables | 15, 14, 6 | 15, 14, 6 |
| Grupos de acciones de fila, menús con nombre y detalles desplegables | 8, 6, 10 | 8, 6, 10 |

Se conservaron todas las firmas y nombres de operación encontrados en el cliente anterior. El contrato [bridge.ts](../../apps/dashboard/web/src/bridge.ts) permanece igual. Por ejemplo, declara `select_chat`, pero ninguna de las dos interfaces lo invoca. La selección visible es por asistente. La comparación se complementa con los recorridos y límites de prueba del final del documento.

## Acceso y navegación

| Superficie | Funciones disponibles | Alternativas, errores y recuperación |
| --- | --- | --- |
| Entrada | Comprobar sesión, iniciar con usuario y contraseña, entrar con la credencial temporal adicional cuando se exige. La credencial adicional se conserva en la pestaña y se retira del enlace visible. | Indicador de carga, acceso denegado, credenciales incorrectas, acceso temporal ausente o inválido, demasiados intentos, fallo de comprobación y reintento. Una sesión caducada devuelve al acceso. |
| Primer ingreso | Contraseña actual, nueva y confirmación. Cambiar o cerrar sesión. | La aplicación queda bloqueada hasta el cambio. Validaciones de coincidencia, contraseña anterior y nueva. Petición en curso y error dentro del formulario. |
| Navegación | Marca para volver al resumen, secciones del espacio y de gestión, ajustes y perfil. Barra lateral en escritorio, iconos con título en tableta, cuatro accesos inferiores y **Más** en móvil. | Se indica la página actual y se filtran los destinos por cuenta. Se conservan las funciones secundarias a través de **Más**. |
| Barra superior | Buscar, estado de conexión en pantallas amplias, abrir Gennie Web si está disponible y crear chat para el asistente elegido. La ayuda de Gennie Web indica el equipo de apertura. | Botón con progreso al abrir. Nuevo chat requiere asistente habilitado, conversación disponible y ausencia de otra operación incompatible. |
| Búsqueda | Botón, ⌘K o Ctrl+K. Filtrar secciones, acción de nuevo chat, asistentes por nombre o ID y encargos por título o ID. Flechas, Intro, clic y Esc. Abrir ficha o entrar al chat. | Sin resultados, permisos de Usuarios, acciones deshabilitadas y devolución del foco al cerrar. |
| Filas y menús | Abrir la ficha pulsando la fila donde corresponde. Tres puntos, clic derecho y teclado de menú contextual o Mayús+F10 en filas con menú. Acciones únicas directas y menús con nombre. | Se respeta la acción de cada botón, enlace, campo o selector dentro de una fila. El texto seleccionado de un mensaje conserva el menú del navegador. Las confirmaciones identifican el elemento afectado. |

El estado general se consulta al iniciar y unos 550 ms después de cada consulta. Se suspende durante una acción global y se descartan resultados antiguos. Se muestran esqueletos de carga, avisos de error y confirmaciones. Un fallo persistente del sondeo se anuncia una sola vez. Un intento manual nuevo puede volver a mostrarlo. El aviso se cierra manualmente o tras ocho segundos. Los mensajes largos permiten desplazamiento.

## 1. Resumen

- **Próxima ejecución** abre el primer encargo con fecha, ordenado por hora, o la lista cuando no hay fecha. La fecha, la zona horaria y el reloj usan la zona de Gennie. Si la fecha no se puede interpretar se conserva el valor recibido. El reloj representa la ejecución prevista.
- **Encargos activos** muestra activos sobre registrados, abre la lista y distingue el módulo desactivado. **Asistentes** muestra el total y abre Chats.
- **Encargos** presenta hasta cinco filas, prioriza los activos y después la actualización reciente. Incluye fuente, título, estado, próxima fecha, ficha, acciones y **Ver todos**. Sin datos ofrece ir a Chats o Ajustes según disponibilidad.
- **Agenda** ordena las tres próximas ejecuciones y da acceso a la ficha y sus acciones. Hay un estado propio para agenda vacía.
- **Conversaciones** ordena hasta cuatro asistentes por actividad. Muestra avatar, nombre, primera línea con formato limitado y hora cuando existen. Se puede abrir un asistente o todos los chats.
- **Servicios** muestra conversación y modelo, proveedor y estado de narración, estado y usuario del bot de Telegram, conexión manual cuando procede y acceso a Ajustes. Distingue desactivación, conexión en progreso, disponibilidad y fallos.
- Los iconos de origen de Encargos se solicitan al backend para aplicaciones de escritorio o sitios compatibles. Se usan indicadores de reserva cuando faltan el origen, su imagen o el avatar del asistente.

## 2. Chats y Proactividad

| Área | Comportamiento y estados |
| --- | --- |
| Asistentes | Lista, filtro, limpieza, coincidencias vacías, perfil desactivado, avatar y selección. En móvil se despliega desde el nombre. Cambiar de perfil conserva el contexto, borrador y cita de cada asistente. |
| Lector | Sesiones locales y de Telegram del asistente, separador de sesión nueva incluso vacía, nombre y hora. Apertura en mensajes recientes, carga al subir o pulsar **Mensajes anteriores**, cursor por asistente, posición de lectura conservada y recarga tras error. |
| Mensajes | Autor, hora, texto del usuario con saltos, respuesta con Markdown restringido, cita, fragmento en curso, herramientas con resultado, **Aviso de Encargos** y **Pregunta de Encargos**. Distingue interrupción, cancelación y fallo. El historial no ejecuta HTML ni carga imágenes remotas. |
| Escribir | Citar desde botón o menú, volver al campo, quitar cita, área extensible, Intro para enviar y Mayús+Intro para nueva línea. Se respeta la composición de caracteres. Se envían asistente, sesión esperada, texto e ID de cita. El acuse correspondiente permite limpiar el borrador enviado sin borrar ediciones posteriores. |
| Turno | Nuevo chat, enviar, detener y estado de detención en curso. Bloqueo por envío vacío, pendiente o servicio desactivado. Tras eliminar una sesión activa se ofrece abrir otra. |
| Historial | Renombrar desde el separador, título obligatorio de hasta 200 caracteres. Eliminar una sesión o, desde **Acciones del historial**, confirmar la eliminación del historial local de todos los asistentes, incluidos los mensajes de Telegram. El historial del proveedor queda aparte. |

### Panel de actividad

Se abre desde Chats con Encargos habilitado. Se actualiza mientras está abierto, aproximadamente cada 750 ms. Tiene botón de cierre, Esc con el foco dentro y retorno al disparador. Muestra conexión, actividad en curso, fecha, fuente, encargo, hallazgos, vencimientos y **Total spent** en USD con las estimaciones disponibles. Permite incluir revisiones rutinarias sin hallazgos. Distingue carga, ausencia de actividad, ausencia de novedades y fallo de lectura.

- **Revisiones** en preparación, ejecución, completadas, canceladas, omitidas, inciertas o rechazadas. Se señalan páginas pendientes, comprobación previa fallida, fuente no disponible u ocupada, lectura inutilizable o excesiva, interrupción y cambios de permiso.
- **Valoración** en cola, en curso, omitida, cancelada o sin confirmar. Incluye consulta a Jev o al Guía, falta de permiso, cola llena y contexto ausente. El asistente puede registrar, avisar, preguntar u ofrecer ayuda.
- **Decisión desplegable** con proveedor, modelo, campos consultados o autorizados, motivo, redacción, estado posterior y criterio del encargo. Los extractos de origen solo corresponden a una consulta en curso y se retiran al perder conexión.
- **Resultados y excepciones** de registro sin aviso, aviso por plantilla, escalamiento, acción autorizada y propuesta de alcance. Se distinguen presupuesto agotado, Guía o credencial ausentes, proveedor sin autorizar, cambio de permiso o política, interrupción, destino ausente, opción incompatible, falta de decisión, rechazo, respuesta inválida, límite de solicitudes, falta de cuota e indisponibilidad.
- **Entrega** pendiente, en redacción, lista, publicada o descartada. Escalamiento pendiente, encolado, agrupado o cubierto por vencimiento. Acción pendiente, confirmada, rechazada o incierta. Se conservan los motivos de respaldo y fallo de redacción cuando se reciben.

## 3. Encargos

**Listado.** Todos, Activos, Programados con próxima fecha y Completados. Búsqueda simultánea por título y descripción, recuento filtrado sobre total, limpieza, lista vacía y módulo desactivado. La ficha muestra origen, descripción, estado, prioridad, método disponible, pendiente o bloqueado, próxima ejecución o ausencia de fecha, aplicaciones y actualización.

**Crear y editar.** Título y descripción obligatorios. Estados activo, pausado, completado y cancelado. Prioridad baja, normal, alta y crítica. La edición JSON permite modificar el documento completo con contexto, motivo, tipo, zona, aviso, recurrencia, aplicaciones y seguimiento. Se puede volver al formulario, cancelar o guardar. Se mantiene la clave de creación o la revisión al editar. Ante un permiso previo acotado a proveedor, **Usar el proveedor del Guía** permite cambiarlo explícitamente. Un fallo de sintaxis o de guardado conserva la edición.

**Acciones.** Ver, editar, preparar plugin cuando hay aplicación web y capacidad disponible, eliminar con confirmación y revisar políticas, propuestas vigentes o archivadas. La gestión avanzada tiene selector, plantilla JSON editable, validación de objeto, espera, error y resultado por encargo.

| Operación avanzada | Datos y efecto |
| --- | --- |
| Configurar política | Identidad, instancia y revisión, revisión esperada de la política, disparador de entrega o preparación, cambio de hora, destino, función y revisión, argumentos, retrasos, fecha límite y activación. La plantilla empieza desactivada. |
| Pausar política y retirar permiso del Guía | ID y revisión esperada de la política. Se presenta el estado devuelto. |
| Consultar diario o ejecución | Política y cursor anterior, o ID de ejecución. Incluye detalle y recibos disponibles. |
| Registrar resolución de ejecución | ID y resolución explícita. |
| Consultar sesión de entrega y disponibilidad de propuestas | Consultas independientes sin parámetros obligatorios en la plantilla. |
| Preparar propuesta | Clave nueva, referencias de encargos, instrucciones y uso del Guía inicialmente desmarcado en JSON. |
| Consultar, cancelar y archivar revisión | ID de revisión, con operaciones distintas. |
| Aplicar o rechazar propuesta | ID de propuesta y decisión explícita. La plantilla empieza con aplicación desactivada. |

**Resultados.** Políticas de seguimiento o entrega, programada, pausada, completada, desactualizada, pendiente de revisión o en curso. Última revisión, próxima fecha, próximo vencimiento observado, Guía autorizado, proveedor anterior y motivo de bloqueo. Hay avisos por diario inaccesible, ejecutor desactivado o ausencia de políticas. En las ejecuciones se muestran hechos locales, campos vacíos, contenido sin cambios desde una fecha, lecturas, consultas, decisiones, llamadas, tokens de entrada y salida o datos ausentes, omisiones, pendientes, cupos y escalamientos inciertos. Las acciones conservan estados, permisos retirados, chat ausente y referencias de propuestas e intentos web o MCP. El resultado técnico sigue disponible.

## 4. Plugins y fuentes MCP

### Catálogo y rutinas

- **Catálogo** con actualización manual, apertura de Gennie Web según disponibilidad, pestañas Plugins y Fuentes MCP, carga y errores. Si está desactivado se ofrece ir a Ajustes. La búsqueda cubre nombre, origen e identificador. Volver a la lista recupera la búsqueda.
- **Herramientas integradas** con descripción, disponibilidad y requisito. La ficha de Captura de pantalla explica su solicitud desde el chat.
- **Nuevo plugin, importar, editar, cancelar, guardar y exportar.** Importación JSON de hasta 256 KiB. Se comprueban formato `lab-js-v1`, campos de texto, funciones y parámetros de tipo objeto. Se informa del archivo excesivo, sintaxis incorrecta, estructura inválida o fallo del servidor. La descarga conserva el JavaScript. Eliminar requiere confirmar en la propia ficha la pérdida del plugin y su historial.
- **Editor.** Nombre, identificador fijo al editar, origen y descripción. Se pueden seleccionar, añadir y quitar funciones manteniendo al menos una. Cada función tiene nombre, descripción, parámetros JSON y código JavaScript. Se guardan clave y revisión esperada. Los errores de parámetros identifican la función.
- **Código y Manifiesto.** Rutina seleccionada en lectura o edición y vista JSON de los metadatos. **Probar** e **Historial** se habilitan para la versión guardada. Cambiar de función reinicia argumentos y resultado.
- **Probar.** Requiere navegador y función guardada. Introducir argumentos JSON, ejecutar y consultar estado, revisión, duración, respuesta o error y actividad desplegable del navegador. **Historial** muestra función, revisión, fecha, duración y estado en curso, ejecutado, fallido o interrumpido. Indica cuando aún no hay ejecuciones.
- **Construir con Ca2Web** para una función o **Construir con Ca2Web Boss** para varias. Formulario con identificador de hasta 64 caracteres según `[a-z][a-z0-9_]{0,63}`, objetivo obligatorio de hasta 8.000 caracteres, construir y guardar o cancelar antes de iniciar. Avisos de navegador desactivado o falta de perfiles y permisos de control. Progreso y trazas del constructor o de ambos perfiles.
- **Comprobación.** Resultado guardado o bloqueo, detalle y análisis, modelo, duración, pruebas y selección entregada, comprobaciones por función y trazas. Se distinguen coincidencia, discrepancia, resultado no concluyente, sin comprobar, fallo de prueba o construcción, bloqueo, parcial, tiempo agotado e interrupción.

### Fuentes MCP

| Lugar | Acciones, validación y resultados |
| --- | --- |
| Lista | Sin fuentes, configurada o desactivada. Añadir, gestionar, eliminar con confirmación y revisión válida. |
| Editor de conexión | JSON con identificador, nombre, conexión, comando, argumentos, variables de entorno y tiempo límite. Plantilla inicial de transporte stdio y 30 segundos. La revisión anterior se envía por separado. |
| Gestión | Activar fuente, editar herramientas permitidas una por línea y guardar permisos. Se recortan espacios y se descartan líneas vacías. Estado ocupado y error local. |
| Conexión | Editar, conectar o desconectar. Se vuelve a consultar la fuente después de cambiar la conexión. |
| Herramientas | Preparar llamada o ejecutar herramienta de una fuente habilitada. JSON con herramienta y argumentos, identificador de fuente y revisión fijados por la ficha. Resultado técnico en diálogo independiente. |
| Intentos | Ver intentos y resolver por ID y resolución. La consulta y la resolución tienen salidas propias. La sintaxis JSON y el tipo objeto se comprueban antes del envío. |

## 5. Empleados y trazas

- **Perfiles.** Actualizar, crear, editar por fila o menú y eliminar con confirmación y revisión. Gennie y el Guía base se protegen de esa eliminación. Columnas de nombre, rol, proveedor, modelo, esfuerzo, estado, ejecución y acciones. Avatar o inicial, asistente principal, sin actividad o en ejecución. Carga, catálogo vacío y error.
- **Editor.** Nombre obligatorio hasta 200 caracteres, rol editable en perfiles compatibles con sugerencias de Asistente, Constructor y Guía. Proveedor, modelo con sugerencias o lista restringida, esfuerzo bajo, medio, alto, muy alto, máximo o ultra cuando aplica. Modelo de texto libre obligatorio hasta 100 caracteres. Personalidad e instrucciones normales o adicionales.
- **Proveedores.** Codex con ChatGPT, OpenAI directo u OpenRouter según perfil. Ca2Web y Boss usan Codex. El Guía permite Jev 1.14 y GPT-6 Luna Decisions por OpenRouter, o GPT-6 Luna por OpenAI directo. Cambiar proveedor actualiza los campos dependientes.
- **Activación y permisos.** Perfil activo, leer, escribir, ejecutar comandos y controlar aplicaciones. Gennie conserva su activación y los permisos locales se deshabilitan para el Guía. Ca2Web expone instrucciones de análisis, construcción y comprobación en lectura. Boss muestra planificación y delegación.
- **Imagen de un asistente existente.** Carga por revisión, elegir PNG, JPEG o WebP, previsualizar o restaurar. Límite de 5 MB, problemas de lectura o descarga y bloqueo del guardado mientras se procesa la imagen. Las respuestas de error mantienen el editor.
- **Trazas.** Acceso desde la fila, el menú y la construcción de plugins. Seguir actividad reciente o seleccionar ejecución de la sesión, operación, tiempo, estados en curso, completada, bloqueada, fallida o interrumpida. Lista con marca temporal, fuente, evento, texto desplegable, recorte y cantidad omitida. El desplazamiento al último evento se puede desactivar y se pausa al abrir un detalle. Hay carga, espera del primer evento, ausencia de ejecuciones y error.

## 6. Usuarios y 7. Mi cuenta

| Sección | Operaciones |
| --- | --- |
| Usuarios, administración | Listar perfiles locales, ver usuario y nombre, administración y cambio de contraseña pendiente. Carga, fallo y reintento. Añadir con usuario, nombre visible opcional y contraseña inicial obligatoria. Crear, cancelar, esperar confirmación o corregir el error. Las cuentas comparten el espacio. |
| Mi cuenta | Guardar usuario de hasta 128 caracteres y nombre visible opcional de hasta 100. Se muestra el perfil actualizado en la navegación, con confirmación o error. |
| Seguridad de la cuenta | Cambiar contraseña actual, nueva y repetición desde un diálogo. Cambiarla cierra las demás sesiones. Cerrar la sesión actual y volver al acceso. |

## 8. Ajustes

| Pestaña | Funciones y variantes |
| --- | --- |
| Narración | Habilitar, seleccionar proveedor, probar voz con el borrador, guardar y esperar recibo de revisión. Se conserva el formulario al cambiar de pestaña. Desactivación, guardado pendiente, confirmación y fallo. Los avisos y chats escritos siguen en texto. |
| Kokoro local | Dora, Álex o Santa. Velocidad obligatoria del 70 al 130 %. Liberar tras 1 a 120 minutos o dejar el tiempo vacío para mantener cargado el modelo. |
| Inworld remoto | ID de voz, idioma, TTS 2 o TTS 2 Flash. Flash permite interpretación estable, equilibrada o creativa. Normalización automática, activada o desactivada. Velocidad del 50 al 150 %. Se informa del procesamiento externo y de posibles cargos. |
| Integraciones | Servicios, reconexión cuando corresponde y consulta de zona horaria. Editar y guardar Encargos, Gennie Web, Conversación, Plugins, Proactividad, Telegram, Transcripción de audio, Narración y Voz de Telegram. Esta última usa el modo Codex al activarla. Los cambios generales se aplican al reiniciar. |
| Telegram | Estado del bot, ayuda de inicio con `/start`, ausencia de usuarios, entregas inciertas, nombre, usuario y acceso pendiente, aprobado o bloqueado. Aprobar o bloquear con confirmación. Sin bot se deshabilitan las acciones. En cuentas aprobadas elegir perfil predeterminado, asistente activo o perfil asignado. Error al cargar perfiles o guardar. |
| Modelos y apariencia | Cargar o liberar Kokoro, ver espera, descarga, carga, listo, error, no disponible o desactivado. Se bloquean acciones incompatibles. Guardar reducción de movimiento. |

### Diagnóstico de Gennie Web en Integraciones

Reservado a administración. Permite consultar el estado de captura, desactivar la captura continua, registrar todos los pasos o mostrar solo fallos. **Ver fallos guardados** está separado de la activación de la traza. La secuencia se actualiza, permite elegir paso y volver a seguir el último.

Cada paso indica acción, hora, estado en curso, completado, fallido o cancelado, código y presencia de captura. El detalle incluye operación o función, paso, intento, fase, estado y causa del ciclo de la pestaña. Indica retención y solicitudes bloqueadas. Hay vista de captura en carga, actual, previa, en actualización, ausente o fallida. Los enlaces HTTP o HTTPS abren la página del fallo, la dirección solicitada, la última URL o la vista previa en otra pestaña. **Detalles técnicos** expande revisión, tiempo, estado de página, direcciones recientes y datos adicionales. Se diferencian fallos de consulta, imagen y guardado.

## Formularios, ventanas y mensajes transversales

Los trece formularios declarados son inicio de sesión, contraseña compartida entre acceso y cuenta, perfil, alta de usuario, envío de chat, cambio de título, editor de encargo, gestión avanzada, editor JSON de MCP, construcción de plugin, empleado, narración e integraciones. Hay además editores con botones propios, entre ellos permisos MCP y rutinas de plugins.

| Tipo | Dónde aparece |
| --- | --- |
| Diálogo de consulta | Ficha de encargo, gestión de fuente MCP, resultado MCP y trazas de empleado. |
| Diálogo de edición | Encargo, cambio de título, configuración u operación MCP, empleado, alta de usuario, contraseña e integraciones. |
| Confirmación de decisión | Aprobar o bloquear en Telegram. Diálogo reutilizado para eliminar chat, historial completo, encargo, empleado o fuente MCP. Cancelar, ejecutar, estado pendiente y fallo. En Plugins el borrado se confirma dentro de la ficha. |
| Otras superficies | Búsqueda global, menú móvil Más, panel de Proactividad, menú contextual y de tres puntos, menús de gestión, ayuda de Gennie Web, selectores, sugerencias, selectores de archivo, detalles desplegables y avisos temporales. |

### Errores y recuperación

1. El navegador comprueba obligatoriedad, formato, intervalos y longitudes declaradas. Los formularios señalan contraseña repetida distinta, falta de texto útil o documento con tipo incorrecto. Los editores indican en español el campo con JSON inválido y, si está disponible, línea y columna. Los mensajes de validación nativa dependen del navegador.
2. El [acceso local](../../apps/dashboard/src/dashboard/auth.rs) distingue usuario con caracteres inválidos, nombre visible excesivo o multilínea, usuario duplicado, cuenta sin permiso, credenciales incorrectas, sesión ausente, contraseña actual incorrecta, nueva inferior a 12 caracteres, demasiado larga o igual a la actual, exceso de intentos con espera de un minuto e indisponibilidad.
3. El [servidor](../../apps/dashboard/src/dashboard.rs) puede rechazar host (421), origen, credencial adicional, permisos o cambio pendiente (403), sesión ausente (401), tipo de contenido (415), tamaño (413), petición inválida (400), conflicto (409), validación u operación rechazada (422), límite de intentos (429), servicio ocupado o detenido (503) y tiempo agotado (504).
4. El cliente distingue red inaccesible, exceso de tamaño, tiempo agotado y fallo general sin detalle. Los comandos ordinarios tienen límite de espera de 45 segundos en el servidor y 47 en el cliente. La ejecución y generación de rutinas tienen tratamiento propio. Tras un tiempo agotado se pide verificar el estado antes de repetir. Un cambio de sesión invalida respuestas antiguas.
5. El panel correspondiente muestra errores del servicio, fuente, proveedor, operación en curso o versión obsoleta cuando llegan. Esos textos dependen de los datos y de la respuesta externa. El inventario cubre los lugares y condiciones que los presentan. Los textos libres externos no forman una lista cerrada.

## Evidencia y límites

- Compilación TypeScript y Vite desde `apps/dashboard/web` con `npm run build`, seguida del ejecutable de desarrollo con `./scripts/dev.sh --build-only`.
- [Sonda de Chromium](../../scripts/probes/dashboard_web.mjs) con SQLite temporal y puerto local efímero. Cubre acceso, migración de perfil, permisos, alta y cambio obligatorio, reapertura, credencial adicional, historial, empleados, encargos, menús, fuentes MCP y ajustes. Incluye JSON inválido y conservación del borrador, limpiar filtros, búsqueda y apertura de ficha, navegación móvil por **Más** y cambio de asistente.
- Capturas con datos ficticios a 320, 390, 860, 1280 y 1440 píxeles de ancho. Cubren presentación, navegación, estados vacíos, edición y error. Hay respuestas simuladas, incluida la apertura del navegador y operaciones de conversación. Véanse las [condiciones de las pruebas](../rules/testing.md#verificación-del-dashboard).
- La comparación de código y los recorridos no verifican todas las combinaciones de permisos y datos, servicios reales de Telegram o voz, construcción remota con Ca2Web, proveedores de modelos ni todos los fallos externos. Las pruebas no usan la cuenta personal, ni requieren despliegue.
