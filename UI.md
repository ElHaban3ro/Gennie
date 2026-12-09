# Dashboard web de Gennie

Ejecuta `cargo run --locked` y abre el enlace que imprime la terminal. El servidor escucha solo en `127.0.0.1:4173`. Para elegir otro puerto, ejecuta `cargo run --locked -- --web-port 4180`. El navegador entra directamente mediante la URL local. Para probar el acceso con credencial temporal, arranca con `cargo run --locked -- --web-auth`. Para detener Gennie y sus helpers, pulsa Ctrl+C en la terminal.

## Espacio de trabajo

- **Resumen** muestra los encargos activos, las ejecuciones previstas, las conversaciones recientes y el estado de los servicios.
- **Chats** muestra una fila por empleado con rol de asistente. El lector reúne sus sesiones del dashboard y Telegram, abre en los mensajes recientes y carga los anteriores al subir. **Nuevo chat** abre un contexto del proveedor para el asistente seleccionado y marca **Nueva sesión** en su historial. **Intro** envía y **Mayús+Intro** añade una línea. **Detener** cancela la respuesta. Renombrar o eliminar una sesión se hace desde su separador. El dashboard funciona sin acceso al micrófono del equipo.
- **Encargos** permite crear, editar y eliminar planes, consultar políticas y propuestas y preparar un plugin si el encargo tiene una aplicación web. La lista y la ficha identifican la fuente principal con su icono cuando está disponible.
- **Plugins** permite administrar recetas publicadas, fuentes MCP y trabajos de construcción. Cuando un intento web del candidato queda pendiente, el menú de su fila en **Construcciones** permite revisarlo incluso antes de publicar. Los plugins web muestran el logo del sitio en el catálogo y en su ficha. **Empleados** permite crear perfiles, editar modelos, esfuerzo, instrucciones y permisos, y retirar perfiles adicionales. El perfil de Gennie reúne también el nombre y la imagen del asistente principal.
- **Ajustes** está al pie de la barra lateral y se divide en Narración, Integraciones, Telegram y Modelos y apariencia. Los cambios generales de integración se aplican al reiniciar. **Habilitar narración** usa la voz seleccionada para el dictado de Live local y las respuestas a audios de Telegram. Los chats escritos y los avisos siguen por texto.

**Abrir Gennie Web** está en la barra superior cuando el navegador está habilitado. Su tooltip indica en qué equipo se abre la ventana.

Los avisos generales aparecen en una tarjeta arriba a la derecha. Se cierran a los ocho segundos o al pulsar **Cerrar aviso**.

En las listas, un clic en la fila abre su ficha cuando está disponible. El botón de **tres puntos** y el **clic derecho** sobre la fila abren el mismo menú de acciones. Acciones únicas como **Citar mensaje** conservan su botón directo y también están disponibles con clic derecho.

Las fichas agrupan las acciones relacionadas en menús con nombre. Guardar, crear y las demás acciones principales siguen visibles. El borrado de todo el historial se encuentra en el menú **Acciones del historial** de **Asistentes**.

**⌘K** en macOS o **Ctrl+K** abre la búsqueda de secciones, asistentes y encargos.

## Integración

`apps/dashboard` produce el ejecutable `gennie` y empaqueta los recursos de React, ShadCN, Inter, Manrope y Geist Mono. El dashboard usa el fondo oscuro y los acentos amarillos del landing de Gennie. Las operaciones usan JSON del mismo origen y una cola acotada hacia la API Rust de bootstrap. El servidor verifica Host y origen, no admite CORS y no accede directamente a SQLite. La política de acceso es independiente del transporte y puede exigir una credencial efímera en el modo opcional.
