use gennie_core::Result;
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Write},
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(30);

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

use gennie_llm::{RealtimePeer, RealtimeStatus, RealtimeTransport};

pub fn codex_transport(microphone: Option<String>) -> RealtimeTransport {
    Box::new(move |stop, status, connect| {
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        Audio::open(microphone.as_deref())?.run(stop, status, connect)
    })
}

impl Audio {
    fn run(
        mut self,
        stop: &AtomicBool,
        status: &mut RealtimeStatus<'_>,
        run_peer: impl FnOnce(&str, &mut RealtimePeer<'_>, &mut RealtimeStatus<'_>) -> Result<()>,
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
            match self.events.recv_timeout(Duration::from_millis(50)) {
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
        run_peer(
            &offer,
            &mut |answer| {
                if let Some(sdp) = answer {
                    self.send(json!({"type":"answer","sdp":sdp}))?;
                }
                let mut connected = false;
                while let Ok(line) = self.events.try_recv() {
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
                if self
                    .reader
                    .as_ref()
                    .is_some_and(|reader| reader.is_finished())
                {
                    return Err("Se cerró la señalización del audio".into());
                }
                if self.child.try_wait()?.is_some() {
                    return Err("El proceso de audio terminó".into());
                }
                Ok(connected)
            },
            status,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transport_supplies_the_offer_and_reaps_its_audio_child() {
        let mut fake = Command::new("sh");
        fake.args(["-c", "printf '%s\n' '{\"type\":\"offer\",\"sdp\":\"v=0\"}'; while IFS= read -r line; do :; done"]);
        let audio = Audio::spawn(fake).unwrap();
        let pid = audio.child.id();
        audio
            .run(&AtomicBool::new(false), &mut |_| {}, |offer, peer, _| {
                assert_eq!(offer, "v=0");
                peer(Some("fixture-answer"))?;
                Ok(())
            })
            .unwrap();
        assert!(
            !Command::new("kill")
                .args(["-0", &pid.to_string()])
                .stderr(Stdio::null())
                .status()
                .unwrap()
                .success()
        );
    }
}
