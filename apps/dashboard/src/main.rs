mod dashboard;
fn main() {
    let mut arguments = std::env::args_os().skip(1);
    let mut web_options = (4173, false);
    if let Some(flag) = arguments.next() {
        if flag == "--mcp" {
            let result = (|| -> gennie_core::Result<()> {
                let socket = arguments.next().ok_or("Falta socket MCP")?;
                if arguments.next().is_some() {
                    return Err("Argumentos sobrantes".into());
                }
                gennie_mcp::bridge(std::path::Path::new(&socket))
            })();
            if result.is_err() {
                eprintln!("No se pudo completar la conexión MCP local");
                std::process::exit(1);
            }
            return;
        }
        let helper = flag == "--prepare-model"
            || flag == "--transcription-worker"
            || flag == "--transcribe-audio";
        if helper {
            let result = (|| -> gennie_core::Result<()> {
                let path = arguments
                    .next()
                    .map(std::path::PathBuf::from)
                    .ok_or("Falta ruta del modelo")?;
                if flag == "--prepare-model" {
                    gennie_transcription::model::prepare(&path, gennie_transcription::worker_emit)
                } else if flag == "--transcribe-audio" {
                    if arguments.next().as_deref() != Some(std::ffi::OsStr::new("--audio-pcm")) {
                        return Err("Falta el audio PCM".into());
                    }
                    let pcm = arguments
                        .next()
                        .map(std::path::PathBuf::from)
                        .ok_or("Falta el audio PCM")?;
                    if arguments.next().is_some() {
                        return Err("Argumentos sobrantes".into());
                    }
                    gennie_transcription::run_file_worker(&path, &pcm)
                } else {
                    let microphone = match arguments.next() {
                        Some(flag) if flag == "--microphone" => Some(
                            arguments
                                .next()
                                .ok_or("Falta micrófono")?
                                .into_string()
                                .map_err(|_| "Micrófono inválido")?,
                        ),
                        Some(_) => return Err("Argumento del worker no reconocido".into()),
                        None => None,
                    };
                    if arguments.next().is_some() {
                        return Err("Argumentos sobrantes".into());
                    }
                    gennie_transcription::run_worker(&path, microphone.as_deref())
                }
            })();
            if let Err(error) = result {
                // Estado para el padre; nunca audio ni transcripción en logs.
                let message = if flag == "--prepare-model" {
                    "No se pudo descargar/verificar Nemotron. Revisa conexión y espacio; reintenta desde Transcripción".to_string()
                } else {
                    error.to_string()
                };
                gennie_transcription::worker_emit(gennie_transcription::Event::Error(message));
                std::process::exit(1);
            }
            return;
        }
        let Some(options) = parse_web_options(std::iter::once(flag).chain(arguments)) else {
            eprintln!("Uso: gennie [--web-port PUERTO] [--web-auth]");
            std::process::exit(1);
        };
        web_options = options;
    }
    if let Err(error) = dashboard::run(web_options.0, web_options.1) {
        eprintln!("Gennie: {error}");
        std::process::exit(1);
    }
}

fn parse_web_options(
    mut arguments: impl Iterator<Item = std::ffi::OsString>,
) -> Option<(u16, bool)> {
    let mut port = None;
    let mut require_token = false;
    while let Some(flag) = arguments.next() {
        match flag.to_str()? {
            "--web-port" if port.is_none() => {
                port = Some(arguments.next()?.to_str()?.parse().ok()?)
            }
            "--web-auth" if !require_token => require_token = true,
            _ => return None,
        }
    }
    Some((port.unwrap_or(4173), require_token))
}
