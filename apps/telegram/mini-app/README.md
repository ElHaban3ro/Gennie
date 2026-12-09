# GPT Live desde Telegram

La Mini App usa el micrófono y el altavoz del dispositivo. El audio viaja por WebRTC a OpenAI con el GPT Live de la sesión ChatGPT de Codex en Gennie. El servicio HTTPS intercambia SDP y verifica la firma de Telegram con su clave pública. La negociación ICE consulta el servidor STUN configurado en `voice.mjs`.

## Voz integrada en el dashboard Rust

El mismo ejecutable de Gennie sirve la pantalla en `/voice/` y la señalización en `/voice/peer`. El dashboard mantiene su listener de loopback. Abre `http://127.0.0.1:4173/voice` con el dashboard en ejecución para ver la pantalla. Para iniciar una llamada, abre la Mini App desde Telegram.

La configuración integrada usa `GENNIE_TELEGRAM_LIVE_URL=https://dashboard.gennie.io/voice` como ejemplo y deja `GENNIE_TELEGRAM_LIVE_SECRET` vacío. Habilita Telegram y Live en modo Codex. `/live` construye las invitaciones sobre esta URL. Antes de cambiar el menú **Live Mode** del bot, queda configurar y validar el proxy HTTPS y el origen externo en la entrada al dashboard.

El worker del bot intercambia SDP con el dashboard en memoria. La identidad y aprobación de Telegram siguen siendo necesarias y el audio viaja por WebRTC entre el dispositivo y OpenAI. No hay segundo proceso de señalización en esta configuración.

## Compatibilidad con la instalación separada

1. En el host que servirá la Mini App, inicia `server.mjs` con Node.js 22 o posterior. Configura `GENNIE_TELEGRAM_LIVE_SECRET` con un valor aleatorio (por ejemplo, generado por `openssl rand -hex 32`). El proceso escucha en loopback y usa `PORT=8787` por defecto. Usa un proxy HTTPS que publique ese origen y desactiva el registro de cadenas de consulta y cuerpos. El relay necesita una sola instancia, ya que las sesiones viven en memoria.
2. En la configuración local de Gennie, apunta `GENNIE_TELEGRAM_LIVE_URL` al origen HTTPS y configura el mismo `GENNIE_TELEGRAM_LIVE_SECRET`. Mantén la sesión de ChatGPT activa en el Codex CLI y usa el bot privado que Gennie ya tiene configurado.
3. En el botón de menú del bot, configura **Live Mode** con la URL HTTPS de la Mini App. Con Gennie abierto, abre ese menú desde el chat privado de una cuenta aprobada, pulsa **Iniciar voz** y concede el micrófono. Para asociar la llamada a un tema concreto, usa `/live` desde ese tema. **Finalizar** libera el micrófono. Si el cliente bloquea la reproducción automática, pulsa **Activar sonido**.

La invitación caduca en tres minutos y se puede usar una sola vez. La sesión dura hasta 15 minutos y se cierra al minimizar la Mini App. Si la versión de Telegram carece de WebRTC o del acceso a micrófono, puedes seguir utilizando las notas de voz.

Al pulsar **Iniciar voz**, la Mini App reproduce un tono local mientras conecta. El tono se corta al conectar, finalizar o fallar y funciona según las capacidades de audio de Telegram en el dispositivo.

## Acceso por el servicio separado

La página pública solo muestra la interfaz. Telegram entrega datos firmados del bot, el usuario y la apertura de la Mini App. S1-2 verifica su vigencia y consume la firma de una sola vez. Gennie mantiene consultas HTTPS salientes al servidor, obtiene la solicitud, vuelve a comprobar la firma y consulta la aprobación en su SQLite. El menú no genera un mensaje para el chat y utiliza su conversación privada general.

El secreto del cliente de señalización queda en Gennie y en el servidor. El token del bot y la sesión de Codex permanecen en el Mac. Gennie negocia la oferta WebRTC a través de su `codex app-server` y devuelve la respuesta al navegador vía S1-2. S1-2 transmite la señalización y mantiene la solicitud temporalmente en memoria. El audio intercambia pistas WebRTC entre el celular y OpenAI, y las herramientas de Gennie se ejecutan localmente según el perfil y permisos existentes. Gennie vuelve a comprobar la aprobación y el perfil asignado durante la llamada. La protección depende también de la cuenta de Telegram, el cliente, el Mac y el servicio público. [Validación de Telegram](https://core.telegram.org/bots/webapps#validating-data-for-third-party-use).

## Verificación local

Ejecuta `cargo test -p gennie -p gennie-telegram --locked` para comprobar el listener del dashboard y el intercambio SDP en el relay Rust con firmas Ed25519 de prueba. Ejecuta `node --test apps/telegram/mini-app/server.test.mjs` para el relay separado. El recorrido con un cliente real de Telegram, micrófono, salida de audio e interrupción requiere un dispositivo y el origen HTTPS configurado.

## Instalación en S1-2

`voice.gennie.io` apunta por DNS de DreamHost al servidor S1-2, accesible con `ssh soc` y después `ssh s1-2`. El contenedor `gennie-voice` usa la imagen oficial de Node 22 fijada por digest, monta los archivos de `/opt/gennie-voice/app` en solo lectura y reinicia automáticamente. El secreto vive en `/opt/gennie-voice/secrets.env` y en el `.env` local de Gennie, con permisos de archivo privados.

Caddy recibe HTTPS en el puerto 443, obtiene el certificado mediante TLS-ALPN y reenvía a `127.0.0.1:8787`. En S1-2 el puerto 80 pertenece a otro servicio. Para verificar la publicación, consulta el registro A en los servidores autoritativos y comprueba que el origen HTTPS devuelve la página. La negociación se comprueba además con la API autenticada. Para una actualización local de Gennie, reinicia la instancia que mantiene el bot para leer la configuración y el ejecutable nuevos.
