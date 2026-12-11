use crate::ToolsModule;
use gennie_core::Result;
use gennie_mcp::{CallContext, ContextTool};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

pub(crate) const SCREEN_CAPTURE: &str = "screen_capture";

pub(crate) const fn screen_capture_supported() -> bool {
    cfg!(target_os = "macos")
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    display: Option<u8>,
    region: Option<Region>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Region {
    x: i32,
    y: i32,
    width: u32,
    height: u32,
}

impl Request {
    fn selector(&self) -> Result<String> {
        match (self.display, &self.region) {
            (None, None) => Ok("-m".into()),
            (Some(display @ 1..=32), None) => Ok(format!("-D{display}")),
            (
                None,
                Some(Region {
                    x,
                    y,
                    width,
                    height,
                }),
            ) if (1..=32768).contains(width)
                && (1..=32768).contains(height)
                && x.checked_add(*width as i32).is_some()
                && y.checked_add(*height as i32).is_some() =>
            {
                Ok(format!("-R{x},{y},{width},{height}"))
            }
            _ => Err(
                "Indica una pantalla válida o una región de tamaño positivo, sin combinar ambas"
                    .into(),
            ),
        }
    }
}

pub(crate) struct CaptureDirectory {
    path: PathBuf,
    sequence: u64,
}

impl CaptureDirectory {
    fn new() -> Result<Self> {
        let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
        let path = std::env::temp_dir()
            .canonicalize()?
            .join(format!("gennie-captures-{}-{stamp}", std::process::id()));
        fs::DirBuilder::new().mode(0o700).create(&path)?;
        Ok(Self { path, sequence: 0 })
    }

    fn next_file(&mut self) -> PathBuf {
        self.sequence += 1;
        self.path.join(format!("captura-{}.jpg", self.sequence))
    }
}

impl Drop for CaptureDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

impl ToolsModule {
    pub fn screen_tool(self: &Arc<Self>) -> Option<ContextTool> {
        if !screen_capture_supported() {
            return None;
        }
        let module = self.clone();
        Some(ContextTool {
            definition: json!({
                "name":SCREEN_CAPTURE,
                "description":"Captura el escritorio real de macOS, solo ante una petición explícita del usuario. {} captura el monitor principal completo. display selecciona otro monitor. region captura un rectángulo en coordenadas globales de pantalla en puntos de macOS (origen arriba a la izquierda del monitor principal). Para enviar por Telegram usa artifact.path en chat_attach_file, sin inventar una ruta. Si falla, informa del error actual y no pruebes herramientas del escritorio de sesiones anteriores.",
                "inputSchema":{
                    "type":"object","additionalProperties":false,
                    "properties":{
                        "display":{"type":"integer","minimum":1,"maximum":32,"description":"1 es el monitor principal"},
                        "region":{
                            "type":"object","additionalProperties":false,
                            "required":["x","y","width","height"],
                            "properties":{
                                "x":{"type":"integer","minimum":i32::MIN,"maximum":i32::MAX},
                                "y":{"type":"integer","minimum":i32::MIN,"maximum":i32::MAX},
                                "width":{"type":"integer","minimum":1,"maximum":32768},
                                "height":{"type":"integer","minimum":1,"maximum":32768}
                            }
                        }
                    },
                    "not":{"required":["display","region"]}
                }
            }),
            call: Box::new(move |args, context| module.capture(args, &context)),
        })
    }

    fn capture(&self, args: Value, context: &CallContext) -> Result<Value> {
        context.check()?;
        let request: Request =
            serde_json::from_value(args).map_err(|_| "Argumentos de captura inválidos")?;
        let selector = request.selector()?;
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Estado de capturas inválido")?;
        context.check()?;
        if !state.active {
            return Err("El módulo de herramientas no está activo".into());
        }
        if state.captures.is_none() {
            state.captures = Some(CaptureDirectory::new()?);
        }
        let path = state
            .captures
            .as_mut()
            .ok_or("No hay almacén de capturas")?
            .next_file();
        let result = (|| {
            capture_native(&selector, &path, context)?;
            let bytes = fs::metadata(&path)?.len();
            if bytes == 0 {
                return Err("macOS devolvió una captura vacía".into());
            }
            fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
            context.check()?;
            Ok(json!({"artifact":{"path":path,"mime_type":"image/jpeg","bytes":bytes}}))
        })();
        if result.is_err() {
            let _ = fs::remove_file(&path);
        }
        result
    }
}

#[cfg(target_os = "macos")]
fn capture_native(selector: &str, path: &Path, context: &CallContext) -> Result<()> {
    use std::{
        process::{Command, Stdio},
        thread,
        time::{Duration, Instant},
    };

    let mut child = Command::new("/usr/sbin/screencapture")
        .args(["-x", "-t", "jpg", selector])
        .arg(path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| "No se pudo abrir la herramienta de captura de macOS")?;
    let start = Instant::now();
    let result = (|| {
        loop {
            context.check()?;
            if let Some(status) = child.try_wait()? {
                if status.success() {
                    return Ok(());
                }
                return Err("macOS no pudo capturar el escritorio. Verifica la pantalla o la región solicitada, la sesión gráfica y el permiso Grabación de pantalla de la aplicación que inicia Gennie".into());
            }
            if start.elapsed() >= Duration::from_secs(8) {
                return Err("Se agotó el plazo de captura de macOS".into());
            }
            thread::sleep(Duration::from_millis(20));
        }
    })();
    if result.is_err() {
        let _ = child.kill();
        let _ = child.wait();
    }
    result
}

#[cfg(not(target_os = "macos"))]
fn capture_native(_: &str, _: &Path, _: &CallContext) -> Result<()> {
    Err("La captura del escritorio está disponible en macOS".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_one_display_or_global_region_without_shell_arguments() {
        let selector = |value| serde_json::from_value::<Request>(value)?.selector();
        assert_eq!(selector(json!({})).unwrap(), "-m");
        assert_eq!(selector(json!({"display":2})).unwrap(), "-D2");
        assert_eq!(
            selector(json!({"region":{"x":-300,"y":20,"width":250,"height":100}})).unwrap(),
            "-R-300,20,250,100"
        );
        for value in [
            json!({"display":0}),
            json!({"display":1,"region":{"x":0,"y":0,"width":20,"height":20}}),
            json!({"region":{"x":0,"y":0,"width":0,"height":20}}),
            json!({"region":{"x":i32::MAX,"y":0,"width":20,"height":20}}),
            json!({"path":"/tmp/example"}),
        ] {
            assert!(selector(value).is_err());
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "Requiere escritorio activo y permiso de grabación de macOS"]
    fn native_tool_captures_a_display_and_a_region() {
        let module = Arc::new(ToolsModule::default());
        module.state.lock().unwrap().active = true;
        let tool = module.screen_tool().unwrap();
        let mut dimensions = Vec::new();
        for args in [
            json!({}),
            json!({"region":{"x":10,"y":10,"width":80,"height":60}}),
        ] {
            let result = (tool.call)(args, CallContext::default()).unwrap();
            let path = Path::new(result["artifact"]["path"].as_str().unwrap());
            let bytes = fs::read(path).unwrap();
            assert!(bytes.starts_with(&[0xff, 0xd8, 0xff]));
            assert_eq!(
                fs::metadata(path).unwrap().permissions().mode() & 0o777,
                0o600
            );
            let output = std::process::Command::new("/usr/bin/sips")
                .args(["-g", "pixelWidth", "-g", "pixelHeight"])
                .arg(path)
                .output()
                .unwrap();
            assert!(output.status.success());
            let output = String::from_utf8(output.stdout).unwrap();
            let dimension = |field| {
                output
                    .lines()
                    .find_map(|line| line.trim().strip_prefix(field)?.trim().parse::<u32>().ok())
                    .unwrap()
            };
            dimensions.push((dimension("pixelWidth:"), dimension("pixelHeight:")));
        }
        let (full_width, full_height) = dimensions[0];
        let (region_width, region_height) = dimensions[1];
        assert!(full_width > region_width && full_height > region_height);
        assert_eq!(region_width * 60, region_height * 80);
    }
}
