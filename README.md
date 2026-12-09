# Gennie

Gennie es un asistente personal que sirve un dashboard web en tu equipo. Puedes conversar por texto o voz, convertir una petición en un encargo que quede registrado y delegar la preparación de herramientas para volver a usarlas. Las conversaciones y los ajustes se guardan en una base SQLite local.

## Qué puedes hacer

- **Conversar.** Escribe o dicta, busca conversaciones anteriores y cita un mensaje para retomarlo. El chat usa tu sesión de Codex.
- **Registrar encargos.** Define qué quieres resolver, qué fuente consultar y cuándo hacer el seguimiento. Puedes guardar el encargo con el método pendiente y decidir después cómo se ejecutará.
- **Preparar plugins.** Desde el chat puedes pedir un plugin web independiente. En **Plugins** puedes editar o eliminar plugins web, administrar fuentes MCP y consultar las construcciones.
- **Configurar empleados.** En **Empleados** puedes crear y editar perfiles, cambiar sus instrucciones y permisos, y eliminar perfiles adicionales.

## Primer arranque

Necesitas Rust 1.92 o posterior y npm con Node.js 20.19 o 22.12 en adelante para compilar. Cargo compila y empaqueta la interfaz. El ejecutable sirve el dashboard en 127.0.0.1:4173 e imprime la URL local. Abre ese enlace en tu navegador. Ingresa con el usuario `admin` y la contraseña inicial `1234`. Gennie te pedirá cambiarla antes de abrir el dashboard. En **Mi cuenta** puedes cambiar tu usuario, nombre visible o contraseña y cerrar sesión. La cuenta administradora puede añadir usuarios desde **Usuarios**. Para usar el chat, instala Codex CLI e inicia sesión con `codex login`.

```sh
cargo run --locked
```

En **Resumen** ves encargos, agenda, conversaciones recientes y servicios. En **Chats**, pulsa **Intro** para enviar y **Mayús+Intro** para añadir una línea. **⌘K** en macOS o **Ctrl+K** abre el buscador. Para detener el backend y sus helpers, pulsa Ctrl+C en la terminal. Cerrar la pestaña permite volver al mismo servicio. [Guía del dashboard](UI.md).

En **Ajustes** puedes editar el nombre del asistente, las integraciones, la voz y el dictado, y administrar el acceso de Telegram.

## Voz, navegador y Telegram

- **Dictado y narración.** Nemotron transcribe localmente. Kokoro sintetiza voz en el equipo. Si eliges Inworld, Gennie envía a ese proveedor el texto que se va a narrar. En macOS, el terminal puede necesitar permiso de micrófono y Accesibilidad para el atajo global.
- **Voz en vivo.** El modo local combina el atajo de dictado con la voz seleccionada y usa el proveedor habitual del chat. GPT Live envía el audio a OpenAI y requiere acceso Live en la cuenta de Codex. Inicia o finaliza ambos modos desde Chats. El audio usa los dispositivos del equipo que ejecuta Gennie. [Preparación y límites de GPT Live](docs/verification/gpt-live.md).
- **Gennie Web.** Usa un perfil de Chromium propio para navegar y trabajar con plugins web. Prepara el navegador con `./scripts/setup_browser.sh`. [Configuración del navegador](docs/decisions/browser.md).
- **Telegram.** Configura `GENNIE_TELEGRAM_BOT_TOKEN` en `.env`. Cada usuario envía `/start` en privado y se aprueba desde **Ajustes → Acceso a Telegram**. El canal admite texto, notas de voz y adjuntos. [Operación de Telegram](docs/decisions/telegram.md).

## Datos y compilación

Gennie lee `.env` si existe en el directorio de ejecución. `GENNIE_ENV` permite elegir otro archivo y `GENNIE_DATABASE_PATH` indica qué base SQLite usar. Si arrancas sin un archivo de configuración ni una ruta explícita, la base queda en `~/Library/Application Support/Gennie/gennie.sqlite3` en macOS o en `${XDG_DATA_HOME:-~/.local/share}/gennie/gennie.sqlite3` en Linux. Ejecuta una instancia por base. [Ejemplo de configuración](.env.example).

```sh
cargo build --release --locked
```

El ejecutable queda en `target/release/gennie` o bajo el directorio indicado por `CARGO_TARGET_DIR`. macOS es la plataforma comprobada. La compilación y ejecución siguen pendientes de verificar en Linux y Windows. La compilación en Linux requiere las cabeceras de ALSA para el audio local. [Mapa de módulos](docs/architecture/modules.md) · [Verificación](docs/rules/testing.md).
