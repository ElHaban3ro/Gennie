# Gennie

Gennie es un asistente personal que corre en tu terminal. Puedes conversar por texto o voz, convertir una petición en un encargo que quede registrado y delegar la preparación de herramientas para volver a usarlas. Las conversaciones y los ajustes se guardan en una base SQLite local.

## Qué puedes hacer

- **Conversar.** Escribe o dicta, busca conversaciones anteriores y cita un mensaje para retomarlo. El chat usa tu sesión de Codex.
- **Registrar encargos.** Define qué quieres resolver, qué fuente consultar y cuándo hacer el seguimiento. Puedes guardar el encargo con el método pendiente y decidir después cómo se ejecutará.
- **Preparar plugins.** Desde el chat puedes pedir un plugin web independiente. Si ya tienes un encargo, la acción **Preparar plugin web** inicia ese trabajo desde su ficha. En **Plugins** también puedes gestionar fuentes MCP y sus permisos.
- **Configurar empleados.** En **Empleados** puedes gestionar perfiles con su propio modelo, instrucciones y permisos. Telegram permite asignar un perfil a cada usuario aprobado.

## Primer arranque

Necesitas Rust 1.92 o posterior y un terminal interactivo. Para usar el chat, instala Codex CLI e inicia sesión con `codex login`.

```sh
cargo run --locked
```

En **Chats**, pulsa **Intro** para enviar y **Ctrl+J** para añadir una línea. **Ctrl+K** abre la navegación y las opciones. **Ctrl+Q** cierra Gennie y sus procesos auxiliares. [Guía de la terminal](UI.md).

En **Ajustes** puedes cambiar el modelo de conversación, el micrófono y la voz. Los cambios de **Modos e integraciones** se aplican al volver a abrir Gennie.

## Voz, navegador y Telegram

- **Dictado y narración.** Nemotron transcribe localmente. Kokoro sintetiza voz en el equipo. Si eliges Inworld, Gennie envía a ese proveedor el texto que se va a narrar. En macOS, el terminal puede necesitar permiso de micrófono y Accesibilidad para el atajo global.
- **Voz en vivo.** El modo local combina el atajo de dictado con la voz seleccionada y usa el proveedor habitual del chat. GPT Live envía el audio a OpenAI y requiere acceso Live en la cuenta de Codex. Para habilitar su entorno, ejecuta `./scripts/setup_live.sh` y abre **Iniciar GPT Live** desde las opciones de Chats. [Preparación y límites de GPT Live](docs/verification/gpt-live.md).
- **Gennie Web.** Usa un perfil de Chromium propio para navegar y trabajar con plugins web. Prepara el navegador con `./scripts/setup_browser.sh`. [Configuración del navegador](docs/decisions/browser.md).
- **Telegram.** Configura `GENNIE_TELEGRAM_BOT_TOKEN` en `.env`. Cada usuario envía `/start` en privado y se aprueba desde **Ajustes → Telegram → Gestionar usuarios**. El canal admite texto, notas de voz y adjuntos. [Operación de Telegram](docs/decisions/telegram.md).

## Datos y compilación

Gennie lee `.env` si existe en el directorio de ejecución. `GENNIE_ENV` permite elegir otro archivo y `GENNIE_DATABASE_PATH` indica qué base SQLite usar. Si arrancas sin un archivo de configuración ni una ruta explícita, la base queda en `~/Library/Application Support/Gennie/gennie.sqlite3` en macOS o en `${XDG_DATA_HOME:-~/.local/share}/gennie/gennie.sqlite3` en Linux. Ejecuta una instancia por base. [Ejemplo de configuración](.env.example).

```sh
cargo build --release --locked
```

El ejecutable queda en `target/release/gennie` o bajo el directorio indicado por `CARGO_TARGET_DIR`. macOS es la plataforma comprobada. La compilación y ejecución siguen pendientes de verificar en Linux y Windows. Para compilar el audio en Linux se requieren las cabeceras de ALSA. [Mapa de módulos](docs/architecture/modules.md) · [Verificación](docs/rules/testing.md).
