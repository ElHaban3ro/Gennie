# Dashboard de Gennie

`cargo run` abre la ventana de trabajo y escribe los logs en la consola. Cargo compila React y ShadCN con Vite y empaqueta los recursos y Geist en el ejecutable. Node.js y npm se necesitan al compilar.

## Espacio de trabajo

- **Resumen** muestra los encargos activos, las ejecuciones previstas, las conversaciones recientes y el estado de los servicios.
- **Chats** presenta el historial, sus citas, el estado de herramientas y las respuestas en curso. Abre mensajes anteriores por páginas. La lectura de otro chat conserva la sesión activa. **Intro** envía y **Mayús+Intro** agrega una línea. **Detener** cancela la respuesta en curso. El borrador permanece hasta que el backend confirma la entrada guardada.
- **Encargos** permite filtrar y abrir la ficha local. La fecha prevista procede del calendario de la política vigente.
- **Plugins** muestra las recetas publicadas, fuentes MCP configuradas y trabajos de construcción visibles. **Empleados** muestra el modelo y las instrucciones de cada perfil.
- **Ajustes** muestra los servicios e integraciones, permite editar el nombre del asistente y aprobar o bloquear usuarios de Telegram. Las opciones avanzadas de la TUI conservan su API Rust.

**⌘K** en macOS o **Ctrl+K** abre la búsqueda de secciones, encargos y chats. Cerrar la ventana solicita el cierre del coordinador.

## Integración

`apps/dashboard` produce el ejecutable `gennie`. Tao aloja la ventana y Wry carga los recursos en la vista web del sistema mediante un esquema privado. El puente acepta operaciones explícitas del documento local y usa una cola acotada para llamar a bootstrap fuera del hilo visual. Los recursos se entregan desde el binario. El dashboard no abre un listener HTTP ni accede a SQLite directamente.
