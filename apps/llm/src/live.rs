//! Adaptador de señalización del app-server para una sesión Live.
use super::*;
use crate::{RealtimePeer, RealtimeStatus};

// El app-server puede delegar antes de publicar la transcripción final.
#[derive(Default)]
struct LiveTurns {
    fresh_speech: bool,
    bound: std::collections::HashSet<String>,
    pending: std::collections::HashMap<String, PendingTurn>,
}
struct PendingTurn {
    started: Instant,
    tools: Vec<crate::ToolUse>,
    finished: bool,
}
impl LiveTurns {
    fn speech(
        &mut self,
        journal: &dyn ConversationJournal,
        thread: &str,
        attributed_turn: Option<&str>,
    ) -> Result<()> {
        self.pending
            .retain(|_, turn| turn.started.elapsed() < Duration::from_secs(8));
        let candidate = match attributed_turn {
            Some(id) => self.pending.remove_entry(id),
            None if self.pending.len() == 1 => {
                let id = self
                    .pending
                    .keys()
                    .next()
                    .cloned()
                    .expect("Un turno pendiente");
                self.pending.remove_entry(&id)
            }
            None => None,
        };
        if let Some((id, pending)) = candidate {
            journal.begin_turn("codex", thread, &id)?;
            for tool in pending.tools {
                journal.record_tool("codex", thread, &id, &tool)?;
            }
            if pending.finished {
                journal.finish_turn("codex", thread, &id)?;
            } else {
                self.bound.insert(id);
            }
            self.fresh_speech = false;
        } else {
            // Si varias delegaciones compiten por una transcripción sin identidad,
            // no asignar su evidencia a una solicitud por suposición.
            self.fresh_speech = self.pending.is_empty() && attributed_turn.is_none();
        }
        Ok(())
    }

    fn event(
        &mut self,
        journal: &dyn ConversationJournal,
        thread: &str,
        event: &Value,
    ) -> Result<()> {
        match event["method"].as_str() {
            Some("turn/started") => {
                let Some(id) = event.pointer("/params/turn/id").and_then(Value::as_str) else {
                    return Ok(());
                };
                if self.bound.contains(id) || self.pending.contains_key(id) {
                    return Ok(());
                }
                self.pending
                    .retain(|_, turn| turn.started.elapsed() < Duration::from_secs(8));
                if self.fresh_speech && self.pending.is_empty() {
                    journal.begin_turn("codex", thread, id)?;
                    self.bound.insert(id.to_owned());
                    self.fresh_speech = false;
                } else if self.pending.len() < 16 {
                    self.pending.insert(
                        id.to_owned(),
                        PendingTurn {
                            started: Instant::now(),
                            tools: Vec::new(),
                            finished: false,
                        },
                    );
                }
            }
            Some("turn/completed") => {
                if let Some(id) = event.pointer("/params/turn/id").and_then(Value::as_str) {
                    if self.bound.remove(id) {
                        journal.finish_turn("codex", thread, id)?;
                    } else if let Some(turn) = self.pending.get_mut(id) {
                        turn.finished = true;
                    }
                }
            }
            _ => {
                if let Some(id) = event.pointer("/params/turnId").and_then(Value::as_str)
                    && let Some(tool) = crate::tool_use::from_notification(event, thread, id)?
                {
                    if self.bound.contains(id) {
                        journal.record_tool("codex", thread, id, &tool)?;
                    } else if let Some(turn) = self.pending.get_mut(id)
                        && turn.tools.len() < 512
                    {
                        turn.tools.push(tool);
                    }
                }
            }
        }
        Ok(())
    }
}

impl Session {
    pub(crate) fn live_with_peer(
        &mut self,
        offer: &str,
        stop: &AtomicBool,
        remote: bool,
        peer: &mut RealtimePeer<'_>,
        status: &mut RealtimeStatus<'_>,
    ) -> Result<()> {
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        if self.settings.provider()? != gennie_configs::conversation::Provider::Codex {
            return Err(
                "La voz en tiempo real de Codex requiere el proveedor Codex con ChatGPT".into(),
            );
        }
        let mut request = json!({
            "threadId":self.thread_id, "model":"gpt-live-1-codex", "version":"v3",
            "outputModality":"audio", "transport":{"type":"webrtc","sdp":offer},
            "includeStartupContext":true, "flushTranscriptTailOnSessionEnd":false
        });
        if remote {
            peer(None)?;
            if stop.load(Ordering::Acquire) {
                return Ok(());
            }
            // El perfil completo ya se carga al abrir el hilo. Live limita este mensaje de arranque.
            request["realtimeStartInstructions"] = json!(
                "Continúa esta conversación por voz con los permisos del hilo. Espera una petición hablada. Si pide una captura o archivo para el chat de Telegram, adjúntalo con chat_attach_file y verifica sent y message_id con chat_attachment_delivery. Devuelve el estado real a la voz. El chat recibe solo los adjuntos solicitados."
            );
            // El contexto inicial guía al modelo de voz sin sustituir su prompt de delegación.
            request["initialItems"] = json!([{
                "role":"developer",
                "text":"Esta es una llamada desde el chat del usuario en Telegram. Si pide que le pases una captura o archivo, delega la petición a Codex de inmediato, indicando que debe enviarlo como adjunto real al chat de origen y comprobar el recibo. Espera su resultado antes de afirmar que llegó. Responde por voz y mantén en la llamada los comentarios de progreso y la conversación."
            }]);
        }
        let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
        status("Conectando GPT Live…");
        self.send(
            json!({"jsonrpc":"2.0","id":70,"method":"thread/realtime/start","params":request}),
        )?;
        let mut answered = false;
        let mut connected = false;
        let mut seen = std::collections::HashSet::new();
        let mut transcript_source = None;
        let mut transcript_count = 0;
        let mut turns = LiveTurns::default();
        let result = (|| -> Result<()> {
            loop {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                if peer(None)? && !connected {
                    connected = true;
                    status("GPT Live conectado");
                }
                if (!answered || !connected) && Instant::now() >= deadline {
                    return Err("GPT Live no respondió a tiempo".into());
                }
                self.check_cancelled()?;
                let event = match self.lines.recv_timeout(Duration::from_millis(50)) {
                    Ok(line) => parse_provider_event(&line)?,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        return Err("Se cerró la comunicación Live con Codex".into());
                    }
                };
                if event["id"] == 70 && event.get("error").is_some() {
                    return Err("Codex rechazó GPT Live".into());
                }
                if event.get("id").is_some() && event.get("method").is_some() {
                    return Err("GPT Live solicitó una acción no admitida".into());
                }
                if event.pointer("/params/threadId").and_then(Value::as_str)
                    != Some(self.thread_id.as_str())
                {
                    continue;
                }
                match event["method"].as_str() {
                    Some("thread/realtime/sdp") => {
                        let sdp = event
                            .pointer("/params/sdp")
                            .and_then(Value::as_str)
                            .ok_or("Respuesta de audio inválida")?;
                        if !answered {
                            connected |= peer(Some(sdp))?;
                        }
                        answered = true;
                    }
                    Some("thread/realtime/error") => {
                        return Err(
                            "OpenAI interrumpió GPT Live; comprueba acceso y cuota de la cuenta"
                                .into(),
                        );
                    }
                    Some("thread/realtime/closed") => break,
                    Some(
                        method @ ("thread/realtime/item/completed"
                        | "thread/realtime/transcript/done"),
                    ) => {
                        let canonical = method == "thread/realtime/item/completed";
                        let item = if canonical {
                            &event["params"]["item"]
                        } else {
                            &event["params"]
                        };
                        if canonical && item["type"] != "transcriptSegment" {
                            continue;
                        }
                        // Elegir una sola superficie por sesión: legacy no proporciona
                        // identidad para reconciliar con seguridad ambas segmentaciones.
                        if transcript_source.is_some_and(|source| source != canonical) {
                            continue;
                        }
                        let role = item["role"]
                            .as_str()
                            .filter(|r| matches!(*r, "user" | "assistant"))
                            .ok_or("Emisor inválido")?;
                        let text = item["text"].as_str().ok_or("Transcripción inválida")?;
                        if text.len() > MAX_REPLY_BYTES {
                            return Err("Transcripción demasiado larga".into());
                        }
                        if text.trim().is_empty() {
                            continue;
                        }
                        if canonical {
                            let id = item["id"].as_str().ok_or("Transcripción sin identidad")?;
                            if !seen.insert(id.to_owned()) {
                                continue;
                            }
                        }
                        if transcript_count >= 4096 {
                            return Err("Finaliza esta sesión Live antes de continuar".into());
                        }
                        transcript_source = Some(canonical);
                        transcript_count += 1;
                        if let Some(journal) = &self.journal {
                            journal.append("codex", &self.thread_id, role, text)?;
                            journal.committed();
                            if role == "user" {
                                let turn = item["turnId"]
                                    .as_str()
                                    .or_else(|| event["params"]["turnId"].as_str());
                                turns.speech(journal.as_ref(), &self.thread_id, turn)?;
                            }
                        }
                    }
                    _ => {
                        if let Some(journal) = &self.journal {
                            turns.event(journal.as_ref(), &self.thread_id, &event)?;
                        }
                    }
                }
            }
            Ok(())
        })();
        let _ = self.send(json!({"jsonrpc":"2.0","id":71,"method":"thread/realtime/stop","params":{"threadId":self.thread_id}}));
        // La finalización del proceso impide que una delegación tardía siga actuando.
        self.process.kill();
        for turn in turns.bound {
            if let Some(j) = &self.journal {
                let _ = j.finish_turn("codex", &self.thread_id, &turn);
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[derive(Default)]
    struct Journal(Mutex<Vec<(String, String)>>, Mutex<Vec<String>>);
    impl ConversationJournal for Journal {
        fn committed(&self) {}
        fn begin_turn(&self, _: &str, _: &str, turn: &str) -> Result<()> {
            assert!(
                self.0
                    .lock()
                    .unwrap()
                    .iter()
                    .any(|(role, _)| role == "user")
            );
            self.1.lock().unwrap().push(format!("begin:{turn}"));
            Ok(())
        }
        fn record_tool(&self, _: &str, _: &str, turn: &str, tool: &crate::ToolUse) -> Result<()> {
            self.1
                .lock()
                .unwrap()
                .push(format!("tool:{turn}:{}", tool.tool));
            Ok(())
        }
        fn finish_turn(&self, _: &str, _: &str, turn: &str) -> Result<()> {
            self.1.lock().unwrap().push(format!("finish:{turn}"));
            Ok(())
        }
        fn activate(
            &self,
            _: &gennie_db::SqliteConnection,
            _: &str,
            _: &str,
            _: Option<&str>,
        ) -> Result<()> {
            Ok(())
        }
        fn append(&self, _: &str, _: &str, role: &str, text: &str) -> Result<()> {
            self.0.lock().unwrap().push((role.into(), text.into()));
            Ok(())
        }
    }
    fn fixture(script: &str, journal: Arc<Journal>) -> Session {
        let mut child = Command::new("sh")
            .args(["-c", script])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .process_group(0)
            .spawn()
            .unwrap();
        let stdin = child.stdin.take().unwrap();
        let stdout = child.stdout.take().unwrap();
        let process = ProcessHandle::default();
        *process.0.lock().unwrap() = Some(child);
        let (tx, lines) = mpsc::channel();
        let reader = std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                if tx.send(line.unwrap()).is_err() {
                    break;
                }
            }
        });
        Session {
            stdin,
            lines,
            reader: Some(reader),
            process,
            thread_id: "test".into(),
            journal: Some(journal),
            cwd: std::env::temp_dir(),
            model: "test".into(),
            effort: "low".into(),
            title_effort: None,
            settings: Settings::default(),
            tool_names: vec![],
            has_mcp: false,
            cancellation: None,
            ticket: None,
            trace: None,
        }
    }
    fn run(session: &mut Session) -> Result<()> {
        session.live_with_peer(
            "v=0",
            &AtomicBool::new(false),
            false,
            &mut |_| Ok(true),
            &mut |_| {},
        )
    }
    #[test]
    fn live_filters_foreign_history_deduplicates_and_reaps_provider() {
        let journal = Arc::new(Journal::default());
        let mut session = fixture(
            r#"
IFS= read -r request
printf '%s\n' '{"id":70,"result":{}}' '{"method":"thread/realtime/sdp","params":{"threadId":"test","sdp":"v=0"}}'
printf '%s\n' '{"method":"thread/realtime/item/completed","params":{"threadId":"other","item":{"id":"x","type":"transcriptSegment","role":"user","text":"foreign"}}}'
printf '%s\n' '{"method":"thread/realtime/item/completed","params":{"threadId":"test","item":{"id":"a","type":"transcriptSegment","role":"user","text":"Hola"}}}' '{"method":"thread/realtime/item/completed","params":{"threadId":"test","item":{"id":"a","type":"transcriptSegment","role":"user","text":"Hola"}}}'
printf '%s\n' '{"method":"thread/realtime/item/completed","params":{"threadId":"test","item":{"id":"b","type":"transcriptSegment","role":"assistant","text":"Buenos días"}}}' '{"method":"thread/realtime/closed","params":{"threadId":"test"}}'
IFS= read -r stop
"#,
            journal.clone(),
        );
        run(&mut session).unwrap();
        assert_eq!(
            *journal.0.lock().unwrap(),
            vec![
                ("user".into(), "Hola".into()),
                ("assistant".into(), "Buenos días".into())
            ]
        );
        assert!(session.process.0.lock().unwrap().is_none());
    }
    #[test]
    fn remote_peer_exchanges_sdp_without_opening_desktop_audio() {
        let journal = Arc::new(Journal::default());
        let mut session = fixture(
            r#"
IFS= read -r request
if [ "${#request}" -gt 4096 ]; then
    printf '%s\n' '{"method":"thread/realtime/error","params":{"threadId":"test"}}'
    exit 1
fi
case "$request" in
    *thread/realtime/start*remote-offer*) ;;
    *) exit 1 ;;
esac
case "$request" in
    *'"initialItems"'*'delega la petición a Codex'*) ;;
    *) exit 1 ;;
esac
case "$request" in
    *'"realtimeStartInstructions"'*chat_attach_file*chat_attachment_delivery*) ;;
    *) exit 1 ;;
esac
printf '%s\n' '{"method":"thread/realtime/sdp","params":{"threadId":"other","sdp":"ignored"}}' '{"method":"thread/realtime/sdp","params":{"threadId":"test","sdp":"remote-answer"}}'
printf '%s\n' '{"method":"turn/started","params":{"threadId":"test","turn":{"id":"live-turn"}}}' '{"method":"item/started","params":{"threadId":"test","turnId":"live-turn","item":{"type":"mcpToolCall","id":"call","server":"gennie","tool":"channel_probe"}}}'
printf '%s\n' '{"method":"thread/realtime/transcript/done","params":{"threadId":"test","role":"user","text":"Hola desde Telegram"}}' '{"method":"turn/completed","params":{"threadId":"test","turn":{"id":"live-turn"}}}' '{"method":"thread/realtime/closed","params":{"threadId":"test"}}'
IFS= read -r stop
"#,
            journal.clone(),
        );
        session.settings.instructions = "Perfil extenso de Gennie. ".repeat(1900);
        let mut answers = Vec::new();
        session
            .live_with_peer(
                "remote-offer",
                &AtomicBool::new(false),
                true,
                &mut |answer| {
                    if let Some(answer) = answer {
                        answers.push(answer.to_owned());
                    }
                    Ok(!answers.is_empty())
                },
                &mut |_| {},
            )
            .unwrap();
        assert_eq!(answers, ["remote-answer"]);
        assert_eq!(
            *journal.0.lock().unwrap(),
            [("user".into(), "Hola desde Telegram".into())]
        );
        assert_eq!(
            *journal.1.lock().unwrap(),
            [
                "begin:live-turn",
                "tool:live-turn:channel_probe",
                "finish:live-turn"
            ]
        );
        assert!(session.process.0.lock().unwrap().is_none());
    }

    #[test]
    fn legacy_final_transcripts_are_saved_without_merging_equal_utterances() {
        let journal = Arc::new(Journal::default());
        let mut session = fixture(
            r#"
IFS= read -r request
printf '%s\n' '{"method":"thread/realtime/sdp","params":{"threadId":"test","sdp":"v=0"}}'
printf '%s\n' '{"method":"thread/realtime/transcript/done","params":{"threadId":"test","role":"assistant","text":"Hola"}}' '{"method":"thread/realtime/transcript/done","params":{"threadId":"test","role":"assistant","text":"Hola"}}'
printf '%s\n' '{"method":"thread/realtime/item/completed","params":{"threadId":"test","item":{"id":"canonical","type":"transcriptSegment","role":"assistant","text":"Hola"}}}' '{"method":"thread/realtime/closed","params":{"threadId":"test"}}'
IFS= read -r stop
"#,
            journal.clone(),
        );
        run(&mut session).unwrap();
        assert_eq!(
            *journal.0.lock().unwrap(),
            vec![
                ("assistant".into(), "Hola".into()),
                ("assistant".into(), "Hola".into())
            ]
        );
    }
    #[test]
    fn provider_error_never_exposes_provider_body() {
        let mut session = fixture(
            r#"IFS= read -r request; printf '%s\n' '{"method":"thread/realtime/error","params":{"threadId":"test","message":"SECRET"}}'; IFS= read -r stop"#,
            Arc::new(Journal::default()),
        );
        let error = run(&mut session).unwrap_err().to_string();
        assert!(!error.contains("SECRET"));
        assert!(session.process.0.lock().unwrap().is_none());
    }
    #[test]
    fn stop_prevents_opening_the_provider_session() {
        let mut session = fixture(
            "while IFS= read -r line; do :; done",
            Arc::new(Journal::default()),
        );
        session
            .live_with_peer(
                "v=0",
                &AtomicBool::new(true),
                false,
                &mut |_| unreachable!(),
                &mut |_| {},
            )
            .unwrap();
    }
}
