//! El archivo de diagnóstico sale del worker. El ámbito lo fija el host.
use super::*;
use std::{fs, io::ErrorKind, path::Path};

const MAX_IMAGE: u64 = 512 * 1024;
const DEBUG_DIRECTORIES: [&str; 3] = ["debug", "debug-failures", "debug-lifecycle"];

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
        self.read_debug_steps(scope, failures, plugin, job, false)
    }

    pub fn local_debug_steps(
        &self,
        failures: bool,
        plugin: Option<&str>,
        job: Option<i64>,
    ) -> Result<Vec<Value>> {
        self.read_debug_steps(None, failures, plugin, job, true)
    }

    fn read_debug_steps(
        &self,
        scope: Option<&str>,
        failures: bool,
        plugin: Option<&str>,
        job: Option<i64>,
        local: bool,
    ) -> Result<Vec<Value>> {
        let mut ids = Vec::new();
        for directory in DEBUG_DIRECTORIES {
            let root = self.inner.root.join(directory);
            match fs::symlink_metadata(&root) {
                Ok(info) if !info.is_dir() => {
                    return Err("Directorio de diagnóstico inválido".into());
                }
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                Err(error) => return Err(error.into()),
                Ok(_) => {}
            }
            let entries = match fs::read_dir(&root) {
                Ok(entries) => entries,
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                Err(error) => return Err(error.into()),
            };
            ids.extend(entries.filter_map(|entry| {
                let entry = entry.ok()?;
                let id = entry.file_name().into_string().ok()?;
                valid_id(&id).then(|| (id, entry.path()))
            }));
        }
        ids.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        let candidate = job.map(|job| format!("job_{job}"));
        Ok(ids
            .into_iter()
            .filter_map(|(id, dir)| {
                let mut step = Self::debug_step(&dir)?;
                if scope.is_some_and(|scope| step["scope"] != scope)
                    || (failures && step["status"] != "failed")
                    || plugin.is_some_and(|plugin| step["plugin"] != plugin)
                    || candidate
                        .as_deref()
                        .is_some_and(|candidate| step["candidate"] != candidate)
                {
                    return None;
                }
                let fields = step.as_object_mut()?;
                fields.remove("scope");
                if !local {
                    fields.remove("url");
                    fields.remove("requested_url");
                    fields.remove("recent_urls");
                }
                step["id"] = json!(id);
                let screenshot = self.debug_image_path(&id);
                step["image"] = json!(screenshot.is_some());
                if scope.is_some() {
                    step["artifact_path"] = json!(screenshot);
                }
                Some(step)
            })
            .take(if scope.is_some() { 24 } else { 360 })
            .collect())
    }

    fn debug_step(dir: &Path) -> Option<Value> {
        if !fs::symlink_metadata(dir).ok()?.is_dir() {
            return None;
        }
        let path = dir.join("step.json");
        let info = fs::symlink_metadata(&path).ok()?;
        if !info.is_file() || info.len() > 16 * 1024 {
            return None;
        }
        serde_json::from_slice(&fs::read(path).ok()?).ok()
    }

    fn debug_image_path(&self, id: &str) -> Option<PathBuf> {
        if !valid_id(id) {
            return None;
        }
        let root = self.inner.root.canonicalize().ok()?;
        DEBUG_DIRECTORIES.into_iter().find_map(|directory| {
            let path = root.join(directory).join(id).join("capture.jpg");
            let info = fs::symlink_metadata(&path).ok()?;
            (info.is_file() && info.len() <= MAX_IMAGE && path.canonicalize().ok()? == path)
                .then_some(path)
        })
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
