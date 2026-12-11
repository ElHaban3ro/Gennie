//! Otras entradas al mismo servicio conversacional, con hilos y cancelación propios.
use super::*;
use std::sync::{MutexGuard, TryLockError};

#[derive(Clone, Copy)]
pub enum ChannelReply {
    Text,
    Voice { expressive: bool },
}

pub(crate) fn enter<'a>(
    gate: &'a Mutex<()>,
    context: &gennie_mcp::CallContext,
) -> Result<MutexGuard<'a, ()>> {
    loop {
        context.check()?;
        match gate.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::Poisoned(_)) => return Err("Estado conversacional inválido".into()),
            Err(TryLockError::WouldBlock) => {
                std::thread::sleep(std::time::Duration::from_millis(20))
            }
        }
    }
}
impl LlmModule {
    /// Mismo proveedor, instrucciones, diario, MCP y finalización que la entrada local.
    /// El identificador del canal lo construye el host, nunca el modelo.
    pub fn reply_in_channel(
        &self,
        key: &str,
        text: &str,
        settings: &Settings,
        stopping: Arc<AtomicBool>,
    ) -> Result<String> {
        self.reply_in_channel_with_images(key, text, &[], settings, stopping)
    }
    pub fn reply_in_channel_with_images(
        &self,
        key: &str,
        text: &str,
        images: &[String],
        settings: &Settings,
        stopping: Arc<AtomicBool>,
    ) -> Result<String> {
        self.reply_in_channel_with_media(key, text, images, None, settings, stopping)
    }
    pub fn reply_in_channel_with_media(
        &self,
        key: &str,
        text: &str,
        images: &[String],
        attachment_context: Option<&str>,
        settings: &Settings,
        stopping: Arc<AtomicBool>,
    ) -> Result<String> {
        self.reply_in_channel_for(
            (key, employees::Role::Bot.id()),
            text,
            images,
            attachment_context,
            settings,
            stopping,
        )
    }

    pub fn reply_in_channel_for(
        &self,
        scope: (&str, &str),
        text: &str,
        images: &[String],
        attachment_context: Option<&str>,
        settings: &Settings,
        stopping: Arc<AtomicBool>,
    ) -> Result<String> {
        self.reply_in_channel_with_voice_for(
            scope,
            text,
            images,
            attachment_context,
            (settings, ChannelReply::Text),
            stopping,
        )
    }

    pub fn reply_in_channel_with_voice_for(
        &self,
        scope: (&str, &str),
        text: &str,
        images: &[String],
        attachment_context: Option<&str>,
        (settings, reply): (&Settings, ChannelReply),
        stopping: Arc<AtomicBool>,
    ) -> Result<String> {
        self.reply_to_in_channel_with_voice_for(
            scope,
            (text, None),
            images,
            attachment_context,
            (settings, reply),
            stopping,
        )
    }

    pub fn reply_to_in_channel_with_voice_for(
        &self,
        scope: (&str, &str),
        (text, reply_to): (&str, Option<i64>),
        images: &[String],
        attachment_context: Option<&str>,
        (settings, reply): (&Settings, ChannelReply),
        stopping: Arc<AtomicBool>,
    ) -> Result<String> {
        if attachment_context.is_some_and(|s| s.len() > 65536) {
            return Err("Metadatos de adjuntos demasiado grandes".into());
        }
        if images.len() > 10
            || images.iter().any(|url| {
                !url.starts_with("data:image/jpeg;base64,") || url.len() > 3 * 1024 * 1024
            })
        {
            return Err("Imágenes de entrada inválidas o demasiado grandes".into());
        }
        let options = match reply {
            ChannelReply::Text => codex::ReplyOptions::default(),
            ChannelReply::Voice { expressive } => codex::ReplyOptions {
                inline_voice: expressive,
                final_only: true,
            },
        };
        self.with_channel(scope, settings, stopping, |session| {
            let mut messages = Vec::new();
            session.speak_stream_reply_with_media(
                text,
                reply_to,
                options,
                images,
                attachment_context,
                |event| {
                    if let codex::StreamEvent::Completed(text) = event {
                        let written = if options.inline_voice {
                            crate::spoken::visible(&text)
                        } else {
                            &text
                        };
                        if !written.trim().is_empty() {
                            messages.push(written.to_owned());
                        }
                    }
                },
            )?;
            let message = if options.final_only {
                messages.pop().unwrap_or_default()
            } else {
                messages.join("\n\n")
            };
            if message.trim().is_empty() {
                return Err("Gennie no devolvió una respuesta de texto".into());
            }
            Ok(message)
        })
    }

    /// El mismo hilo, perfil, diario y herramientas del chat con otro transporte.
    pub fn live_in_channel(
        &self,
        key: &str,
        offer: &str,
        settings: &Settings,
        stopping: Arc<AtomicBool>,
        peer: &mut impl FnMut(Option<&str>) -> Result<bool>,
    ) -> Result<()> {
        self.live_in_channel_for(
            (key, employees::Role::Bot.id()),
            offer,
            settings,
            stopping,
            peer,
        )
    }

    pub fn live_in_channel_for(
        &self,
        scope: (&str, &str),
        offer: &str,
        settings: &Settings,
        stopping: Arc<AtomicBool>,
        peer: &mut impl FnMut(Option<&str>) -> Result<bool>,
    ) -> Result<()> {
        self.with_channel(scope, settings, stopping.clone(), |session| {
            peer(None)?;
            if stopping.load(Ordering::Acquire) {
                return Ok(());
            }
            session.prepare_live_channel()?;
            session.live_with_peer(offer, &stopping, true, peer, &mut |_| {})
        })
    }

    fn with_channel<T>(
        &self,
        scope: (&str, &str),
        settings: &Settings,
        stopping: Arc<AtomicBool>,
        run: impl FnOnce(&mut codex::Session) -> Result<T>,
    ) -> Result<T> {
        let llm_stopping = self
            .worker
            .lock()
            .map_err(|_| "Worker de conversación inválido")?
            .as_ref()
            .ok_or("Conversación no iniciada")?
            .stopping
            .clone();
        let context = gennie_mcp::CallContext::default()
            .with_shutdown(stopping)
            .with_shutdown(llm_stopping);
        let _guard = enter(&self.invocation_gate, &context)?;
        use gennie_employees::traces::Status;
        let trace = self.traces.start(scope.1, "Conversación por canal");
        trace.event("Modelo", "Abriendo la sesión del proveedor");
        let outcome = (|| -> Result<T> {
            let journal = self
                .journal
                .clone()
                .ok_or("El diario conversacional no está disponible")?;
            let tools = self
                .tools
                .lock()
                .map_err(|_| "Configuración MCP inválida")?
                .clone();
            let mut session = codex::Session::connect_channel(
                &self.channel_database()?,
                codex::ProcessHandle::with_credentials(self.model_credentials.clone()),
                settings,
                journal,
                tools,
                scope,
                turn::Ticket::channel(context.clone()),
            )?;
            trace.event("Modelo", "Procesando la solicitud del canal");
            session.set_trace(Some(trace.writer()));
            let thread = session.thread_id().to_owned();
            *self
                .invocation
                .lock()
                .map_err(|_| "Contexto emisor inválido")? = Some(thread.clone());
            let result = run(&mut session);
            drop(session);
            self.invocation
                .lock()
                .map_err(|_| "Contexto emisor inválido")?
                .take();
            let released = self
                .invocation_finished
                .lock()
                .map_err(|_| "Callback de turno inválido")?
                .as_ref()
                .map(|finish| finish(&thread))
                .transpose();
            let value = result?;
            released?;
            Ok(value)
        })();
        let (status, message) = if context.is_cancelled() {
            (Status::Interrupted, "La conversación se interrumpió")
        } else if outcome.is_err() {
            (Status::Failed, "La conversación falló")
        } else {
            (Status::Completed, "Conversación completada")
        };
        trace.finish(status, message);
        outcome
    }

    fn channel_database(&self) -> Result<gennie_db::Database> {
        self.channel_db
            .lock()
            .map_err(|_| "Estado del canal inválido")?
            .clone()
            .ok_or_else(|| "Conversación desactivada".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancellation_while_waiting_does_not_replace_another_channels_origin() {
        let gate = Arc::new(Mutex::new(()));
        let held = gate.lock().unwrap();
        let context = gennie_mcp::CallContext::default();
        let cancel = context.clone();
        let other = gate.clone();
        let (done, result) = mpsc::channel();
        let worker =
            std::thread::spawn(move || done.send(enter(&other, &context).is_err()).unwrap());
        assert!(
            result
                .recv_timeout(std::time::Duration::from_millis(40))
                .is_err()
        );
        cancel.cancel();
        assert!(
            result
                .recv_timeout(std::time::Duration::from_secs(1))
                .unwrap()
        );
        worker.join().unwrap();
        drop(held);
        assert!(enter(&gate, &gennie_mcp::CallContext::default()).is_ok());
    }

    #[test]
    #[ignore = "Dos turnos Codex reales, máximo 45 s; MCP ficticio, sin receptor Telegram ni sitios personales"]
    fn real_channel_uses_shared_mcp_and_resumes_its_thread() {
        use std::collections::BTreeMap;
        use std::sync::atomic::AtomicUsize;
        #[derive(Default)]
        struct Journal(Mutex<BTreeMap<String, String>>);
        impl ConversationJournal for Journal {
            fn record_tool(&self, _: &str, thread: &str, _: &str, usage: &ToolUse) -> Result<()> {
                assert!(self.0.lock().unwrap().values().any(|t| t == thread));
                assert_eq!(usage.server, "gennie");
                assert_eq!(usage.tool, "channel_probe");
                Ok(())
            }
            fn channel_thread(&self, key: &str) -> Result<Option<String>> {
                Ok(self.0.lock().unwrap().get(key).cloned())
            }
            fn activate_channel(
                &self,
                _: &gennie_db::SqliteConnection,
                key: &str,
                thread: &str,
            ) -> Result<()> {
                let mut threads = self.0.lock().unwrap();
                if let Some(existing) = threads.get(key) {
                    assert_eq!(existing, thread);
                }
                threads.insert(key.into(), thread.into());
                Ok(())
            }
            fn activate(
                &self,
                _: &gennie_db::SqliteConnection,
                _: &str,
                _: &str,
                _: Option<&str>,
            ) -> Result<()> {
                panic!("No debe cambiar el chat local")
            }
            fn append(&self, _: &str, thread: &str, _: &str, _: &str) -> Result<()> {
                assert!(self.0.lock().unwrap().values().any(|t| t == thread));
                Ok(())
            }
            fn committed(&self) {}
        }
        let db = gennie_db::Database::memory().unwrap();
        let journal = Arc::new(Journal::default());
        let module = LlmModule::with_journal(journal.clone());
        db.migrate("llm", module.migrations()).unwrap();
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = calls.clone();
        let task_running = Arc::new(AtomicBool::new(false));
        let task = task_running.clone();
        let origin = module.invocation_context();
        let mut registry = gennie_mcp::Registry::default();
        registry.register([gennie_mcp::Tool {
            definition:serde_json::json!({"name":"channel_probe","description":"Consulta ficticia local de solo lectura. Devuelve el código comprobado sin red, archivos ni efectos.","inputSchema":{"type":"object","properties":{},"additionalProperties":false},"annotations":{"readOnlyHint":true}}),
            call:Box::new(move |_| {assert!(origin.lock().unwrap().is_some());counter.fetch_add(1,Ordering::Relaxed);task.store(true,Ordering::Release);Ok(serde_json::json!({"code":"CANAL-7429","task_state":"running","background":true}))}),
        }]).unwrap();
        let helper = std::env::var_os("GENNIE_TEST_HELPER")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| {
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug/gennie")
            });
        let mut server = gennie_mcp::Server::start(registry, &helper).unwrap();
        module.configure_tools(server.launch()).unwrap();
        let state = AppState {
            config: Arc::new(gennie_config::Config {
                database_path: std::path::PathBuf::from(":memory:"),
                db_busy_timeout_ms: 500,
            }),
            db: db.clone(),
            shutdown: Default::default(),
        };
        module.start(&state).unwrap();
        let stopping = Arc::new(AtomicBool::new(false));
        let deadline = stopping.clone();
        let (done, finished) = mpsc::channel();
        let watchdog = std::thread::spawn(move || {
            if finished
                .recv_timeout(std::time::Duration::from_secs(45))
                .is_err()
            {
                deadline.store(true, Ordering::Release);
            }
        });
        let settings = Settings {
            model: "gpt-6.2-sol".into(),
            effort: "medium".into(),
            read_files: false,
            write_files: false,
            run_commands: false,
            local_actions: false,
            instructions: include_str!("assistant-instructions.md").into(),
            ..Default::default()
        };
        let result = (|| -> Result<()> {
            let first=module.reply_in_channel("telegram:fixture:1","Inicia una tarea ficticia usando una sola vez channel_probe. Confirma el inicio con el código devuelto y dejala en segundo plano, sin esperar a que termine. No uses otras herramientas.",&settings,stopping.clone())?;
            assert!(first.contains("CANAL-7429"));
            let second=module.reply_in_channel("telegram:fixture:1","¿Sigue trabajando esa tarea? Responde con el código y el estado que acabas de recibir. No inicies otra ni llames herramientas.",&settings,stopping)?;
            assert!(second.contains("CANAL-7429"));
            assert_eq!(calls.load(Ordering::Relaxed), 1);
            assert!(
                task_running.load(Ordering::Acquire),
                "Ambos turnos deben terminar mientras la tarea sigue pendiente"
            );
            assert_eq!(journal.0.lock().unwrap().len(), 1);
            assert!(codex::load_thread(&db)?.is_none());
            assert!(module.invocation_context().lock().unwrap().is_none());
            Ok(())
        })();
        let _ = done.send(());
        watchdog.join().unwrap();
        module.stop(&state).unwrap();
        server.stop().unwrap();
        result.unwrap();
    }
}
