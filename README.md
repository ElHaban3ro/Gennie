# Gennie

Asistente personal en la terminal. Usa Rust y SQLite para el historial, Codex CLI para conversar, Nemotron para dictado y Kokoro o Inworld para narración. Laya y Recordatorios son módulos independientes.

## Ejecutar

Requiere Rust 1.92 o posterior y un terminal interactivo. En macOS, el módulo EventKit necesita el SDK y `swiftc`. En Linux, el backend de audio de CPAL requiere las cabeceras de ALSA. La disponibilidad de las integraciones nativas depende del sistema.

```sh
cargo run
```

En Chats, escribe y envía con Intro o con el botón Enviar. Ctrl+J agrega una línea. Usa la barra lateral con el ratón o Ctrl+K para abrir la navegación y las opciones. Ctrl+Q cierra Gennie y sus procesos hijos. [Diseño y teclado](UI.md).

Gennie usa `.env` del directorio de ejecución cuando existe. `GENNIE_ENV` permite elegir otro archivo. Para seleccionar una base existente, apunta `GENNIE_DATABASE_PATH` a su ruta. Las rutas relativas se resuelven desde el directorio del archivo de configuración explícito. Sin archivo ni ruta explícita, usa `~/Library/Application Support/Gennie/gennie.sqlite3` en macOS o `${XDG_DATA_HOME:-~/.local/share}/gennie/gennie.sqlite3` en Linux. Ejecuta una instancia por base. [Ejemplo de configuración](.env.example).

Si Gennie indica que otra instancia controla las ejecuciones de la base, sal de esa instancia y vuelve a ejecutar `cargo run`. Usa Ctrl+Q en la TUI o ⌘Q en el escritorio anterior. El archivo `.executions.lock` puede seguir existiendo después del cierre. El sistema libera el bloqueo cuando se cierra el descriptor.

Para conversar, instala Codex CLI e inicia sesión con `codex login`. Consultar otro chat conserva el hilo activo. Gennie almacena historial local y usa la autenticación de Codex. El terminal puede necesitar permisos de micrófono y Accesibilidad para audio y el atajo global.

## Telegram

Completa `GENNIE_TELEGRAM_BOT_TOKEN` en `.env` con el token de BotFather y abre Gennie. La integración usa la sesión de Codex para las respuestas. Admite fotos, documentos, vídeos, animaciones, stickers y audios en el chat, con transcripción local y entrega de archivos confirmada por Telegram. El usuario escribe `/start` en privado y un operador aprueba su cuenta desde **Ajustes → Telegram → Gestionar usuarios**. Allí también se puede bloquear la cuenta o asignarle un arquitecto dedicado. [Diseño y operación](docs/decisions/telegram.md).

## Compilar

```sh
cargo build --release --locked
```

El resultado está en `target/release/gennie`, o en el directorio indicado por `CARGO_TARGET_DIR`. El mismo binario implementa la interfaz y los helpers de dictado y MCP. `./scripts/dev.sh --build-only` compila en debug y `./scripts/build.sh` compila en release. La compilación no inicia Gennie.

macOS es la plataforma comprobada. Linux requiere validación de compilación y ejecución en un host de destino. Windows sigue pendiente por el transporte MCP basado en sockets Unix e IO POSIX. Recordatorios requiere EventKit. Ver [arquitectura](docs/architecture/overview.md) y [verificación](docs/rules/testing.md).

## Voz GPT Live experimental

Prepara el runtime con `./scripts/setup_live.sh`. En Chats, abre Opciones y elige **Iniciar GPT Live**. **Finalizar GPT Live** cierra la sesión. Usa auriculares. La entrada utiliza el micrófono elegido en Dictado y la salida, el dispositivo predeterminado. El audio se envía a OpenAI y puede consumir cuota o generar cargos. Requiere sesión ChatGPT de Codex y acceso Live de la cuenta. [Preparación y límites](docs/verification/gpt-live.md).
