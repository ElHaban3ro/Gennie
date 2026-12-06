# Interfaz de terminal

La interfaz vive en `bootstrap/src/tui`. [UI.md](../../UI.md) define la navegación, el foco y los recorridos. La interfaz consume la API Rust de bootstrap y recibe el último estado publicado. El coordinador conserva SQLite, proveedores, procesos y validación.

- Mantener IO fuera del bucle del terminal. Confirmar guardados con el estado publicado después del commit. Los fallos conservan el borrador.
- Usar foco visible, controles clicables, atajos documentados y la paleta de [UI.md](../../UI.md). Comprobar el compositor con Intro, Ctrl+J y el botón Enviar. Verificar texto Unicode, pegado, scroll y terminal estrecho.
- En Ajustes, abrir la edición desde la categoría o su acción principal. Usar campos según el tipo de dato y confirmar el guardado de voz y dictado con el recibo del worker correspondiente.
- Leer historia por páginas con sus identidades y usar evidencia del backend. Consultar otra sesión conserva el hilo activo. Enviar una cita transmite el ID y el texto nuevo.
- Conservar consentimientos, revisiones y diario de las operaciones existentes. Confirmar explícitamente borrados y el envío de audio de GPT Live.
- Cerrar el coordinador y restaurar el terminal. Mantener las figuras de escritorio retiradas.
