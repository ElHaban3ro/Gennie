//! Audio local y señalización Live; el proveedor conserva las credenciales.
use super::*;
use std::io::Write;

struct Audio {
    child: Child,
    input: ChildStdin,
    events: Receiver<String>,
    reader: Option<JoinHandle<()>>,
}
impl Drop for Audio {
    fn drop(&mut self) {
        let _ = self.input.write_all(b"{\"type\":\"stop\"}\n");
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(reader) = self.reader.take() {
            let _ = reader.join();
        }
    }
}
impl Audio {
    fn open(microphone: Option<&str>) -> Result<Self> {
        let home = std::env::var_os("HOME").ok_or("HOME no disponible")?;
        let python =
            PathBuf::from(home).join("Library/Application Support/soc/live/.venv/bin/python");
        if !python.is_file() {
            return Err("Prepara GPT Live con scripts/setup_live.sh".into());
        }
        let mut command = Command::new(python);
        command.args(["-u", "-c", include_str!("../python/live_audio.py")]);
        command.env_remove("GENNIE_LIVE_MICROPHONE");
        if let Some(name) = microphone {
            command.env("GENNIE_LIVE_MICROPHONE", name);
        }
        Self::spawn(command)
    }
    fn spawn(mut command: Command) -> Result<Self> {
        let mut child = command
            .env_remove("OPENAI_API_KEY")
            .env_remove("CODEX_API_KEY")
            .env_remove("ACCESS_TOKEN")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let input = child.stdin.take().ok_or("Audio sin entrada")?;
        let stdout = child.stdout.take().ok_or("Audio sin salida")?;
        let (tx, events) = mpsc::sync_channel(8);
        let reader = std::thread::spawn(move || {
            let mut source = BufReader::new(stdout);
            loop {
                let mut line = Vec::new();
                match std::io::Read::take(&mut source, 262145).read_until(b'\n', &mut line) {
                    Ok(0) | Err(_) => break,
                    Ok(_) if line.len() > 262144 => break,
                    _ => {
                        if tx
                            .try_send(String::from_utf8_lossy(&line).into_owned())
                            .is_err()
                        {
                            break;
                        }
                    }
                }
            }
        });
        Ok(Self {
            child,
            input,
            events,
            reader: Some(reader),
        })
    }
    fn send(&mut self, value: Value) -> Result<()> {
        serde_json::to_writer(&mut self.input, &value)?;
        self.input.write_all(b"\n")?;
        self.input.flush()?;
        Ok(())
    }
}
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
    pub(crate) fn live(
        &mut self,
        microphone: Option<&str>,
        stop: &AtomicBool,
        status: &mut impl FnMut(&str),
    ) -> Result<()> {
        self.live_with_audio(Audio::open(microphone)?, stop, status)
    }
    fn live_with_audio(
        &mut self,
        mut audio: Audio,
        stop: &AtomicBool,
        status: &mut impl FnMut(&str),
    ) -> Result<()> {
        status("GPT Live: preparando micrófono…");
        let deadline = Instant::now() + HANDSHAKE_TIMEOUT;
        let offer = loop {
            if stop.load(Ordering::Acquire) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err("El audio no inició a tiempo".into());
            }
            match audio.events.recv_timeout(Duration::from_millis(50)) {
                Ok(line) => {
                    let event: Value = serde_json::from_str(&line)?;
                    if event["type"] == "offer" {
                        break event["sdp"]
                            .as_str()
                            .ok_or("Oferta de audio inválida")?
                            .to_owned();
                    }
                    if event["type"] == "error" {
                        return Err("No se pudo abrir el audio de GPT Live. Revisa micrófono y dispositivo de salida".into());
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("El proceso de audio terminó".into());
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        };
        self.live_with_peer(
            &offer,
            stop,
            false,
            &mut |answer| {
                if let Some(sdp) = answer {
                    audio.send(json!({"type":"answer","sdp":sdp}))?;
                }
                let mut connected = false;
                while let Ok(line) = audio.events.try_recv() {
                    let event: Value = serde_json::from_str(&line)?;
                    if event["type"] == "error"
                        || matches!(
                            event["state"].as_str(),
                            Some("failed" | "closed" | "disconnected")
                        )
                    {
                        return Err("Se interrumpió el audio de GPT Live".into());
                    }
                    connected |= event["state"] == "connected";
                }
                if audio
                    .reader
                    .as_ref()
                    .is_some_and(|reader| reader.is_finished())
                {
                    return Err("Se cerró la señalización del audio".into());
                }
                if audio.child.try_wait()?.is_some() {
                    return Err("El proceso de audio terminó".into());
                }
                Ok(connected)
            },
            status,
        )
    }

    pub(crate) fn live_with_peer(
        &mut self,
        offer: &str,
        stop: &AtomicBool,
        remote: bool,
        peer: &mut impl FnMut(Option<&str>) -> Result<bool>,
        status: &mut impl FnMut(&str),
    ) -> Result<()> {
        if stop.load(Ordering::Acquire) {
            return Ok(());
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
        }
    }
    fn audio() -> Audio {
        let mut command = Command::new("sh");
        command.args(["-c", "printf '%s\\n' '{\"type\":\"offer\",\"sdp\":\"v=0\"}'; while IFS= read -r line; do :; done"]);
        Audio::spawn(command).unwrap()
    }
    #[test]
    fn live_filters_foreign_history_deduplicates_and_reaps_processes() {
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
        let audio = audio();
        let pid = audio.child.id();
        session
            .live_with_audio(audio, &AtomicBool::new(false), &mut |_| {})
            .unwrap();
        assert_eq!(
            *journal.0.lock().unwrap(),
            vec![
                ("user".into(), "Hola".into()),
                ("assistant".into(), "Buenos días".into())
            ]
        );
        assert!(session.process.0.lock().unwrap().is_none());
        assert!(
            !Command::new("kill")
                .args(["-0", &pid.to_string()])
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success()
        );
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
        session
            .live_with_audio(audio(), &AtomicBool::new(false), &mut |_| {})
            .unwrap();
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
        let error = session
            .live_with_audio(audio(), &AtomicBool::new(false), &mut |_| {})
            .unwrap_err()
            .to_string();
        assert!(!error.contains("SECRET"));
        assert!(session.process.0.lock().unwrap().is_none());
    }
    #[test]
    fn stop_before_offer_reaps_audio_without_sending_provider_request() {
        let mut session = fixture(
            "while IFS= read -r line; do :; done",
            Arc::new(Journal::default()),
        );
        session
            .live_with_audio(audio(), &AtomicBool::new(true), &mut |_| {})
            .unwrap();
    }
}
