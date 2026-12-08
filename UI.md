# Gennie en la terminal

La TUI conserva la composición del escritorio original. La barra vertical abre las secciones, el panel lateral reúne búsqueda, ficha del asistente e historial desplegable, y la cabecera del lector muestra el asistente y sus acciones. Las respuestas se leen a la izquierda. Las entradas del usuario van a la derecha, con el tinte miel del escritorio. El compositor ocupa el pie del lector y crece con el borrador.

```text
     Chats                       ◉ Gennie                 + Nuevo   Opciones
 ◫   Buscar conversaciones…     ───────────────────────────────────────────
 ▣   ◉ Gennie
 ◇   Te encontré dos opciones.                           Organiza mis pendientes
 ▤
     ▸ Conversaciones           Te encontré dos opciones. Podemos empezar
                                 por lo que vence esta semana.

                                 Escribe un mensaje…                  Enviar ↵
 ⚙                              Conectado
```

El terminal usa su propia fuente. La jerarquía depende de pesos, márgenes y superficies. Paleta del escritorio adaptada a celdas: barra `#202124`, lector `#24262c`, lateral `#282a2e`, selección `#36383b`, burbuja de usuario `#413b2c` y texto `#e8e9ed`. La sección y el foco tienen indicadores legibles. En ancho reducido, la barra se conserva y Tab alterna lista, lector y compositor.

## Manejo

- Clic en la barra lateral para navegar. Ctrl+K abre las secciones y acciones con teclado. Ctrl+F abre la búsqueda de conversaciones. Tab y Mayús+Tab recorren los paneles. Las flechas mueven la selección y avanzan por el historial. Intro abre la fila.
- Intro o el botón Enviar envían desde el compositor. Ctrl+J agrega una línea. Ctrl+N inicia conversación. El mismo botón permite detener una respuesta o finalizar GPT Live. Ctrl+X detiene la respuesta.
- Los errores se muestran bajo el compositor y el borrador permanece hasta el acuse del mensaje guardado. El lector permite citar, localizar el original y consultar referencias desde Opciones o Ctrl+K.
- En Ajustes, Intro abre el editor de la sección. Voz, Dictado y Conversación y permisos se editan con campos, interruptores y selectores. Guardar aplica el formulario. Un error conserva el borrador.
- Ajustes carga la configuración guardada del constructor. Al seleccionar Constructor de plugins se ven directamente Modelo y Esfuerzo, con Editar encima de los campos; clic o Intro abre su formulario. Guardar conserva instrucciones, permisos y revisión, actualiza los valores visibles y se aplica a las próximas construcciones, independientemente del modelo de conversación.
- En Ajustes → Telegram puedes ver el bot conectado, aprobar o bloquear usuarios y asignar un perfil a cada cuenta aprobada. El estado muestra las entregas inciertas.
- Los contratos estructurados de Encargos, Plugins y Empleados conservan sus editores y validación Rust. Ctrl+S guarda ediciones. Escape cierra los diálogos y Ctrl+Q solicita salir.
- Ajustes incluye Modos e integraciones. Los cambios se aplican al volver a abrir Gennie. El modo local usa el atajo de Dictado y la voz de salida configurada.
- GPT Live requiere confirmación del envío de audio a OpenAI y posible cargo. Usa el micrófono guardado y la salida predeterminada. Conserva el borrador escrito.

## Integración

`cargo run` inicia el binario de `apps/tui`, que consume el coordinador de `bootstrap`. Ratatui dibuja la interfaz y Crossterm gestiona los eventos. El cierre restaura el terminal.

Plugins respeta los trabajos ocultos. Un trabajo terminado cuyo plugin ya no existe deja de ocupar el catálogo solo cuando la lectura del catálogo confirma su ausencia; el diario histórico se conserva y una respuesta ocupada o no disponible no se presenta como vacía.
