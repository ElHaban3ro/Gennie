//! Herramientas del chat: el host fija origen y permisos, nunca el modelo.
use gennie_mcp::ContextTool;
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};
#[derive(Clone, Default)]
pub(crate) struct Observations(
    Arc<Mutex<std::collections::BTreeMap<String, std::collections::VecDeque<PathBuf>>>>,
);
impl Observations {
    fn allows(&self, key: &str, path: &std::path::Path) -> bool {
        let Ok(path) = path.canonicalize() else {
            return false;
        };
        self.0
            .lock()
            .is_ok_and(|map| map.get(key).is_some_and(|paths| paths.contains(&path)))
    }
}
pub(crate) fn tools(
    telegram: gennie_telegram::Controller,
    db: gennie_db::Database,
    invocation: Arc<Mutex<Option<String>>>,
    _browser: gennie_browser::Controller,
    root: PathBuf,
    observations: Observations,
) -> Vec<ContextTool> {
    let control = telegram.clone();
    let context = Arc::new(move || {
        let thread = invocation
            .lock()
            .map_err(|_| "Origen inválido")?
            .clone()
            .ok_or("No hay un turno activo")?;
        let key = gennie_presence::channels::key_for_thread(&db, &thread)?
            .ok_or("Esta operación requiere el chat de Telegram de origen")?;
        let profile = control.channel_profile(&key)?;
        let settings = crate::runtime::telegram_settings(&db, profile.as_deref())?;
        Ok(gennie_telegram::tools::Channel {
            key,
            read_files: settings.read_files,
        })
    });
    gennie_telegram::tools::contextual_tools(
        telegram,
        root,
        context,
        Arc::new(move |key, path| observations.allows(key, path)),
    )
}
/// Solo los archivos realmente devueltos por una herramienta de este origen habilitan lectura limitada.
pub(crate) fn observe_browser_tools(
    tools: &mut [ContextTool],
    db: gennie_db::Database,
    invocation: Arc<Mutex<Option<String>>>,
    browser: gennie_browser::Controller,
    observations: Observations,
) {
    fn paths(value: &Value, out: &mut Vec<PathBuf>) {
        if out.len() >= 32 {
            return;
        }
        match value {
            Value::Object(map) => {
                for (key, value) in map {
                    if key == "path" {
                        if let Some(path) = value.as_str() {
                            out.push(path.into());
                        }
                    } else {
                        paths(value, out)
                    }
                }
            }
            Value::Array(items) => {
                for value in items {
                    paths(value, out)
                }
            }
            _ => {}
        }
    }
    for tool in tools.iter_mut().filter(|t| {
        matches!(
            t.definition["name"].as_str(),
            Some("browser_screenshot" | "browser_pdf" | "browser_download")
        )
    }) {
        let previous = std::mem::replace(
            &mut tool.call,
            Box::new(|_, _| Err("Herramienta no preparada".into())),
        );
        let db = db.clone();
        let invocation = invocation.clone();
        let browser = browser.clone();
        let observed = observations.clone();
        tool.call = Box::new(move |args, context| {
            let listing = args["action"] == "list";
            let result = previous(args, context)?;
            if !listing {
                let thread = invocation.lock().ok().and_then(|v| v.clone());
                if let Some(key) = thread
                    .as_deref()
                    .map(|thread| gennie_presence::channels::key_for_thread(&db, thread))
                    .transpose()?
                    .flatten()
                {
                    let mut candidates = Vec::new();
                    paths(&result, &mut candidates);
                    if let Ok(mut map) = observed.0.lock() {
                        let queue = map.entry(key).or_default();
                        for path in candidates
                            .into_iter()
                            .filter(|path| browser.is_artifact(path))
                        {
                            if let Ok(path) = path.canonicalize() {
                                if !queue.contains(&path) {
                                    queue.push_back(path);
                                }
                                while queue.len() > 128 {
                                    queue.pop_front();
                                }
                            }
                        }
                    }
                }
            }
            Ok(result)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Folder(PathBuf);
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn folder() -> Folder {
        let path = std::env::temp_dir().join(format!(
            "gennie-attachment-probe-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&path).unwrap();
        Folder(path.canonicalize().unwrap())
    }
    #[test]
    fn observation_permissions_are_bound_to_the_channel_and_regular_artifact() {
        let folder = folder();
        let artifacts = folder.0.join("artifacts");
        std::fs::create_dir(&artifacts).unwrap();
        let file = artifacts.join("shot.jpg");
        std::fs::write(&file, b"fixture").unwrap();
        let observed = Observations::default();
        observed
            .0
            .lock()
            .unwrap()
            .entry("channel-one".into())
            .or_default()
            .push_back(file.canonicalize().unwrap());
        assert!(observed.allows("channel-one", &file));
        assert!(!observed.allows("channel-two", &file));
        let browser = gennie_browser::Controller::new(folder.0.clone());
        assert!(browser.is_artifact(&file));
        let other = folder.0.join("outside.jpg");
        std::fs::write(&other, b"private").unwrap();
        assert!(!browser.is_artifact(&other));
        #[cfg(unix)]
        {
            let link = artifacts.join("escape.jpg");
            std::os::unix::fs::symlink(&other, &link).unwrap();
            assert!(!browser.is_artifact(&link));
        }
    }
    #[test]
    fn a_browser_capture_is_attachable_only_in_its_observed_channel() {
        use gennie_core::AppModule;
        let folder = folder();
        let db = gennie_db::Database::memory().unwrap();
        let presence = gennie_presence::PresenceModule::default();
        let llm = gennie_llm::LlmModule::default();
        let telegram = gennie_telegram::Telegram::new(None, |_, _, _, _| unreachable!());
        db.migrate("presence", presence.migrations()).unwrap();
        db.migrate("llm", llm.migrations()).unwrap();
        db.migrate("telegram", telegram.migrations()).unwrap();
        let mut profile =
            gennie_llm::architects::load(&db, gennie_llm::architects::Role::Bot).unwrap();
        profile.read_files = false;
        profile.write_files = false;
        gennie_llm::architects::save(&db, &profile).unwrap();
        let journal = presence.conversation_journal(db.clone());
        db.with_connection(|c|{
            for (user,key,thread) in [(1,"channel-a","thread-a"),(2,"channel-b","thread-b")] {
                c.execute("INSERT INTO telegram_users(bot_id,user_id,name,access) VALUES(1,?1,'Fixture','approved')",[user])?;
                c.execute("INSERT INTO telegram_channel_routes(channel_key,bot_id,user_id,chat_id,topic_id,reply_to_message_id) VALUES(?1,1,?2,?2,0,42)",gennie_db::params![key,user])?;
                journal.activate_channel(c,key,thread)?;
            }Ok(())
        }).unwrap();
        let browser = gennie_browser::Controller::new(folder.0.clone());
        let path = folder.0.join("artifacts/shot.jpg");
        std::fs::create_dir(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"captured bytes").unwrap();
        let invocation = Arc::new(Mutex::new(Some("thread-a".into())));
        let observed = Observations::default();
        let control = telegram.controller(db.clone());
        let mut sends = tools(
            control.clone(),
            db.clone(),
            invocation.clone(),
            browser.clone(),
            folder.0.join("cache"),
            observed.clone(),
        );
        let sender = sends
            .iter_mut()
            .find(|t| t.definition["name"] == "chat_attach_file")
            .unwrap();
        assert!(
            (sender.call)(
                serde_json::json!({"path":path}),
                gennie_mcp::CallContext::default()
            )
            .is_err()
        );
        let captured = path.clone();
        let mut captures = vec![ContextTool {
            definition: serde_json::json!({"name":"browser_screenshot"}),
            call: Box::new(move |_, _| Ok(serde_json::json!({"artifact":{"path":captured}}))),
        }];
        observe_browser_tools(&mut captures, db, invocation.clone(), browser, observed);
        (captures[0].call)(serde_json::json!({}), gennie_mcp::CallContext::default()).unwrap();
        let receipt = (sender.call)(
            serde_json::json!({"path":path}),
            gennie_mcp::CallContext::default(),
        )
        .unwrap();
        assert_eq!(receipt["status"], "ready");
        assert_eq!(
            control
                .attachment_bytes("channel-a", receipt["attachment"]["id"].as_i64().unwrap())
                .unwrap(),
            b"captured bytes"
        );
        *invocation.lock().unwrap() = Some("thread-b".into());
        assert!(
            (sender.call)(
                serde_json::json!({"path":path}),
                gennie_mcp::CallContext::default()
            )
            .is_err()
        );
        assert!(
            (sender.call)(
                serde_json::json!({"path":path,"chat_id":999}),
                gennie_mcp::CallContext::default()
            )
            .is_err()
        );
    }
}
