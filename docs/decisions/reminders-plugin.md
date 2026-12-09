# Reminders plugin

Histórico. El módulo fue retirado del producto y los comandos de esta etapa corresponden a su versión original.

> Contexto histórico: la UI descrita aquí fue retirada al migrar a Flutter. La cara, presencia flotante, globos y sus sondas no forman parte del producto vigente. Para arquitectura y verificación actuales, consultar los documentos de arquitectura y reglas del índice. Las migraciones y los datos conservan su historia.

`gennie-reminders-plugin` conecta Gennie con Recordatorios de macOS mediante EventKit. `bootstrap` registra el módulo `reminders_plugin`, activo por defecto, sin tablas ni variables de entorno nuevas. El crate compila un ejecutable Swift local durante el build y expone un `Controller` Rust para consultar listas y recordatorios, crear, leer, editar y borrar. La aplicación de Gennie todavía no presenta estos datos en la UI ni se los entrega a la IA; ese cableado queda para otro cambio.

Cuando el Asistente crea un recordatorio con una herramienta disponible, sus instrucciones preservan el título y la fecha u hora acordada. Usa las notas para guardar contexto proporcionado por el usuario que cambie la interpretación del aviso, como un límite de entrega. El [conector actual de seguimiento](../../scripts/connectors/README.md#recordatorios-de-macos) permite leer las notas y el Encargo decide explícitamente si las comparte con el Guía.

Cada operación del controlador envía una petición JSON a un proceso breve. Los métodos son bloqueantes y deben invocarse desde un worker, nunca desde el hilo Slint. El build incorpora los bytes del puente en el crate; al iniciar se extrae a `~/Library/Application Support/soc/reminders-plugin/`, con permiso de ejecución local, para que Gennie funcione aunque se mueva su binario. macOS pide acceso completo a Recordatorios para la identidad del puente `com.fer.gennie.reminders-bridge`; un rechazo se devuelve como error. No se guarda una copia de los recordatorios en SQLite ni se registran títulos o notas.

El módulo inicia un observador propio de `EKEventStoreChanged`, espera su confirmación hasta 35 segundos y lo detiene al cerrar. Un rechazo de permisos o desconexión se devuelve como error. EventKit avisa de cambios en el almacén, sin indicar qué recordatorio cambió: el puente compara identificadores y campos con una instantánea previa y emite `created`, `updated` o `deleted`. `Controller::drain_changes` entrega identificador y tipo, sin contenido. Ante una reconexión futura habría que releer la fuente; la señal es efímera, no una cola durable ni una notificación de entrega del recordatorio al usuario.

Las pruebas locales del 2026-10-14 confirmaron listas, creación, consulta, edición, listado, evento `created`, borrado de un recordatorio temporal, ciclo de vida del controlador Rust y cierre del observador en la cuenta de este Mac. No demuestran sincronización remota en todos los proveedores ni notificaciones de vencimiento.
