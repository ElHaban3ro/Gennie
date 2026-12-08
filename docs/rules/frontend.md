# Dashboard de escritorio

La interfaz vive en `apps/dashboard`. [UI.md](../../UI.md) define la navegación y los recorridos. El dashboard consume la API Rust de bootstrap. El coordinador conserva SQLite, proveedores, procesos y validación.

- Usar los componentes ShadCN de la app, Geist empaquetada y color discreto para estados. Mantener los controles compactos, con foco visible y textos de estado legibles.
- Mantener IO fuera del hilo de la ventana. Confirmar guardados con el estado publicado después del commit. Los fallos conservan el borrador.
- Leer historia por páginas con sus identidades y usar evidencia del backend. Consultar otra sesión conserva el hilo activo. Enviar una cita transmite el ID y el texto nuevo.
- Conservar consentimientos, revisiones y diario de las operaciones existentes. Cerrar el coordinador con la ventana.
- Alojar recursos locales en el esquema privado y mantener desactivadas la navegación externa y las nuevas ventanas. Usar [reglas de pruebas](testing.md) para distinguir la revisión de la interfaz de la validación de servicios.
