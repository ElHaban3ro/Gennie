# Dashboard web local

La interfaz vive en `apps/dashboard`. [UI.md](../../UI.md) define la navegación y los recorridos. El dashboard consume la API Rust de bootstrap. El coordinador conserva SQLite, proveedores, procesos y validación.

- Usar los componentes ShadCN de la app y los tokens del tema oscuro de Gennie. Inter se usa en la interfaz y los títulos, Manrope en las acciones y Geist Mono en datos técnicos. Reservar el amarillo para acciones principales, navegación activa y énfasis, y usar tonos semánticos en los estados. Mantener los controles compactos, con foco visible y textos de estado legibles.
- Mantener IO fuera del hilo de la ventana. Confirmar guardados con el estado publicado después del commit. Los fallos conservan el borrador.
- Leer el historial por asistente y por páginas con identidad y cursor propios. Abrir en el tramo reciente y preservar el punto de lectura al anteponer mensajes. Señalar una sesión nueva dentro del historial, incluso vacía. Cambiar de asistente conserva los contextos activos. Enviar lleva el asistente, la sesión esperada, el texto y el ID de la cita si existe.
- Conservar consentimientos, revisiones y diario de las operaciones existentes. El servidor controla la vida del coordinador.
- Servir recursos embebidos desde el mismo origen de loopback. El historial renderizado no ejecuta HTML ni carga imágenes remotas. Usar [reglas de pruebas](testing.md) para distinguir la revisión de la interfaz de la validación de servicios.
