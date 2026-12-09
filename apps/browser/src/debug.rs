//! El archivo de diagnóstico sale del worker. El ámbito lo fija el host.
use super::*;
use std::{fs, io::ErrorKind, path::Path};

const MAX_IMAGE: u64 = 512 * 1024;

fn valid_id(id: &str) -> bool {
    id.len() == 50
        && id.as_bytes()[..13].iter().all(u8::is_ascii_digit)
        && id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

impl Controller {
    pub fn debug_enabled(&self) -> Result<bool> {
        self.attempt_store()?.0.with_connection(|c| {
            Ok(c.query_row(
                "SELECT enabled FROM browser_debug_settings WHERE id=1",
                [],
                |r| r.get(0),
            )?)
        })
    }

    pub fn set_debug_enabled(&self, enabled: bool) -> Result<()> {
        let store = self.attempt_store()?;
        store.0.with_connection(|c| {
            c.execute(
                "UPDATE browser_debug_settings SET enabled=?1 WHERE id=1",
                [enabled],
            )?;
            self.inner.debug_enabled.store(enabled, Ordering::Release);
            Ok(())
        })
    }

    pub fn debug_steps(
        &self,
        scope: Option<&str>,
        failures: bool,
        plugin: Option<&str>,
        job: Option<i64>,
    ) -> Result<Vec<Value>> {
        let root = self.inner.root.join("debug");
        match fs::symlink_metadata(&root) {
            Ok(info) if !info.is_dir() => return Err("Directorio de diagnóstico inválido".into()),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
            Ok(_) => {}
        }
        let entries = match fs::read_dir(&root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error.into()),
        };
        let mut ids: Vec<_> = entries
            .filter_map(|entry| entry.ok())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|id| valid_id(id))
            .collect();
        ids.sort_unstable_by(|a, b| b.cmp(a));
        let candidate = job.map(|job| format!("job_{job}"));
        Ok(ids
            .into_iter()
            .filter_map(|id| {
                let mut step = self.debug_step(&id)?;
                if scope.is_some_and(|scope| step["scope"] != scope)
                    || (failures && step["status"] != "failed")
                    || plugin.is_some_and(|plugin| step["plugin"] != plugin)
                    || candidate
                        .as_deref()
                        .is_some_and(|candidate| step["candidate"] != candidate)
                {
                    return None;
                }
                step.as_object_mut()?.remove("scope");
                step["id"] = json!(id);
                let screenshot = self.debug_image_path(&id);
                step["image"] = json!(screenshot.is_some());
                if scope.is_some() {
                    step["artifact_path"] = json!(screenshot);
                }
                Some(step)
            })
            .take(if scope.is_some() { 24 } else { 120 })
            .collect())
    }

    fn debug_step(&self, id: &str) -> Option<Value> {
        let dir = self.inner.root.join("debug").join(id);
        if !fs::symlink_metadata(&dir).ok()?.is_dir() {
            return None;
        }
        let path = dir.join("step.json");
        let info = fs::symlink_metadata(&path).ok()?;
        if !info.is_file() || info.len() > 4096 {
            return None;
        }
        serde_json::from_slice(&fs::read(path).ok()?).ok()
    }

    fn debug_image_path(&self, id: &str) -> Option<PathBuf> {
        if !valid_id(id) {
            return None;
        }
        let root = self.inner.root.canonicalize().ok()?.join("debug");
        let path = root.join(id).join("capture.jpg");
        let info = fs::symlink_metadata(&path).ok()?;
        (info.is_file() && info.len() <= MAX_IMAGE && path.canonicalize().ok()? == path)
            .then_some(path)
    }

    pub fn debug_image(&self, id: &str) -> Result<Vec<u8>> {
        let path = self
            .debug_image_path(id)
            .ok_or("La captura ya no está disponible")?;
        Ok(fs::read(path)?)
    }

    pub fn is_debug_artifact(&self, path: &Path) -> bool {
        let Some(id) = path
            .parent()
            .and_then(Path::file_name)
            .and_then(|name| name.to_str())
        else {
            return false;
        };
        self.debug_image_path(id).is_some_and(|image| image == path)
    }
}
