# Acceso al dashboard

Gennie adapta al entorno local el flujo de Metra en `apps/auth` y su capa de criptografía Rust. Conserva el administrador `admin`, la contraseña temporal `1234`, el hash bcrypt sin truncamiento, el estado de cambio obligatorio y la revocación transaccional. Gennie mantiene una cuenta administradora y admite usuarios locales adicionales. Las cuentas autenticadas usan el mismo espacio de trabajo. El administrador conserva su permiso por ID aunque cambie su usuario. Cada cuenta edita su usuario, nombre visible y contraseña. El administrador crea las demás cuentas con una contraseña inicial de cambio obligatorio.

Bootstrap entrega la conexión SQLite existente a `gennie-auth`. La migración `auth/0001` añade tablas propias. La `0002` agrega el nombre visible opcional y conserva credenciales y sesiones existentes. El hash inicial se crea solo cuando la tabla de cuentas está vacía. Un reinicio conserva la contraseña cambiada. Las nuevas contraseñas requieren al menos 12 caracteres y admiten hasta 71 bytes. La cookie de sesión usa `HttpOnly` y `SameSite=Strict`. Se limita al host `127.0.0.1` con ruta `/` y contiene un valor aleatorio de 256 bits. La base guarda el SHA-256 de ese valor y el vencimiento de ocho horas. Al cambiar la contraseña se reemplaza la cookie y se revocan todas las sesiones anteriores en la misma transacción. Cerrar sesión revoca el token actual. El límite local de verificación es de cinco intentos por cuenta y por minuto, con un cupo compartido para nombres inexistentes. El límite se aplica al ingreso y a la comprobación de la contraseña actual y el dashboard admite hasta dos operaciones bcrypt simultáneas.

## Inventario HTTP

| Método y ruta | Acceso |
|---|---|
| `GET` / `HEAD` en `/` y `/index.html` | Público. Entrega el HTML de la aplicación que carga el formulario de ingreso. |
| `GET` / `HEAD` en archivos existentes de `/assets/` | Público. JavaScript, CSS y fuentes compiladas del dashboard. |
| `GET` / `HEAD` en `/voice`, `/voice/` y sus tres recursos embebidos | Público. Sirve la interfaz de la Mini App con una política de contenido propia. |
| `POST /voice/peer` | Origen web exacto y relay integrado habilitado. La oferta exige identidad firmada de Telegram y las operaciones posteriores, la credencial de la llamada. |
| `POST /api/auth/login` | Público para presentar credenciales. Verifica origen, cuerpo JSON y límite de intentos. |
| `POST /api/auth/session`, `/api/auth/password`, `/api/auth/logout` | Sesión válida, incluida la sesión restringida de primer ingreso. |
| `POST /api/auth/profile` | Sesión válida con contraseña cambiada. Edita la cuenta de esa sesión. |
| `POST /api/auth/users`, `/api/auth/create-user` | Sesión del administrador con contraseña cambiada. |
| `POST /api/command` | Sesión válida con contraseña cambiada. Incluye estado, historial, avatares, logos, conversaciones, encargos, plugins, empleados, ajustes, Telegram y acciones del navegador. |
| Cualquier método o ruta fuera de las excepciones anteriores | Exige sesión con contraseña cambiada antes de llegar al router o su fallback. |

La cookie se emite sobre HTTP de loopback para ser compatible con versiones de WebKit que exigen HTTPS para aceptar el atributo `Secure`. Si se añade TLS, la cookie deberá exigirlo con ese atributo. [Comportamiento de WebKit](https://webkit.org/blog/17967/news-from-wwdc26-webkit-in-safari-27-beta/).

Todas las peticiones verifican `Host`. Las operaciones HTTP verifican el origen exacto y el servidor escucha únicamente en `127.0.0.1`. El modo `--web-auth` conserva la credencial temporal de terminal como condición adicional para el ingreso y demás rutas privadas. El frontend espera la confirmación de sesión antes de montar el espacio de trabajo.

El alcance de la sesión es el transporte HTTP. MCP local usa un socket Unix en un directorio privado del usuario del sistema. Telegram usa su autorización por chat privado. Sus controles se aplican de forma independiente porque acceden al backend por sus transportes propios. El inicio de sesión web tampoco media el acceso directo a los archivos por parte del usuario del sistema operativo.

La sonda focalizada ejecuta HTTP y Chromium con SQLite temporal. Comprueba Host, origen, archivos públicos, operaciones anónimas, cambio obligatorio, revocación, vencimiento, límite de intentos, credenciales tras reinicio, edición de perfil, altas, límites de administración, registros anteriores y el modo de enlace temporal. [Sonda del dashboard](../../scripts/probes/dashboard_web.mjs).
