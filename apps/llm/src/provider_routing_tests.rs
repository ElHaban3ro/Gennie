use super::*;
use gennie_configs::conversation::Provider;
use std::io::{Read, Write};
use std::net::TcpListener;

fn responses_fixture() -> (String, JoinHandle<(String, Value)>) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let origin = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        let began = Instant::now();
        let mut stream = loop {
            match listener.accept() {
                Ok((stream, _)) => break stream,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(
                        began.elapsed() < Duration::from_secs(20),
                        "La API ficticia no recibió la solicitud"
                    );
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("{error}"),
            }
        };
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut reader = BufReader::new(&mut stream);
        let mut headers = String::new();
        loop {
            let mut line = String::new();
            assert_ne!(reader.read_line(&mut line).unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            headers.push_str(&line);
        }
        let length = headers
            .lines()
            .find_map(|line| {
                let (name, value) = line.split_once(':')?;
                name.eq_ignore_ascii_case("content-length")
                    .then(|| value.trim().parse().unwrap())
            })
            .unwrap();
        let mut input = vec![0; length];
        reader.read_exact(&mut input).unwrap();
        let response = [
            json!({"type":"response.created","response":{"id":"response_fixture"}}),
            json!({"type":"response.output_item.done","item":{
                "id":"message_fixture","type":"message","role":"assistant","phase":"final_answer",
                "content":[{"type":"output_text","text":"{\"message\":\"Recibido\"}"}]
            }}),
            json!({"type":"response.completed","response":{
                "id":"response_fixture","usage":{"input_tokens":3,"output_tokens":2,"total_tokens":5}
            }}),
        ]
        .map(|event| format!("event: {}\ndata: {event}\n\n", event["type"].as_str().unwrap()))
        .concat();
        write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len()).unwrap();
        (headers, serde_json::from_slice(&input).unwrap())
    });
    (origin, server)
}

#[test]
fn only_the_selected_key_is_given_to_the_model_process() {
    let credentials = crate::ModelCredentials::new(Some("fixture-openai".into()), None);
    let mut command = Command::new("codex");
    credentials
        .configure(&mut command, Provider::OpenAi)
        .unwrap();
    assert!(
        command
            .get_envs()
            .any(|(key, value)| key == "GENNIE_CODEX_OPENAI_KEY"
                && value == Some(std::ffi::OsStr::new("fixture-openai")))
    );
    assert!(
        command
            .get_args()
            .any(|arg| arg == "shell_environment_policy.exclude=[\"GENNIE_CODEX_OPENAI_KEY\",\"GENNIE_CODEX_OPENROUTER_KEY\"]")
    );
    assert!(
        command
            .get_args()
            .all(|arg| !arg.to_string_lossy().contains("fixture-openai"))
    );
    assert!(
        credentials
            .configure(&mut Command::new("codex"), Provider::OpenRouter)
            .is_err()
    );
}

#[test]
#[ignore = "Usa el app-server instalado y Responses en loopback con credenciales ficticias"]
fn installed_app_server_routes_and_keeps_histories_separate_when_changing_provider() {
    let root = std::env::temp_dir().join(format!(
        "gennie-provider-routing-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(root.clone());
    let credentials =
        crate::ModelCredentials::new(Some("fixture-openai".into()), Some("fixture-router".into()));
    let mut previous: Option<String> = None;
    for (provider, model, key, prompt, should_resume) in [
        (
            Provider::OpenAi,
            "gpt-6-luna",
            "fixture-openai",
            "Mensaje inicial de OpenAI",
            false,
        ),
        (
            Provider::OpenAi,
            "gpt-6-luna",
            "fixture-openai",
            "Mensaje de continuación de OpenAI",
            true,
        ),
        (
            Provider::OpenRouter,
            "openai/gpt-5.6-sol",
            "fixture-router",
            "Mensaje nuevo de OpenRouter",
            false,
        ),
    ] {
        let (origin, server) = responses_fixture();
        let id = crate::providers::codex_id(provider);
        let settings = Settings {
            provider: provider.id().into(),
            model: model.into(),
            read_files: false,
            write_files: false,
            run_commands: false,
            local_actions: false,
            ..Settings::default()
        };
        let mut session = Session::spawn(
            ProcessHandle::with_credentials(credentials.clone()),
            root.clone(),
            &settings,
            None,
            &[
                format!("model_providers.{id}.base_url=\"{origin}\""),
                "web_search=\"disabled\"".into(),
            ],
            false,
            None,
        )
        .unwrap();
        session.authenticate_model(&settings).unwrap();
        let (thread, resumed) = session
            .open_selected_thread(previous.as_deref(), "Contesta al mensaje ficticio.")
            .unwrap();
        assert_eq!(resumed, should_resume);
        let thread_id = thread["thread"]["id"].as_str().unwrap();
        if !resumed {
            assert_ne!(previous.as_deref(), Some(thread_id));
            session.persist_new_thread(thread_id).unwrap();
            previous = Some(thread_id.to_owned());
        }
        let (text, _) = session
            .render_scoped_turn_with_timeout(thread_id, prompt, ScopedOutput::Message, 15, false)
            .unwrap();
        assert_eq!(
            crate::delegation::validate_rendered(&text).unwrap(),
            "Recibido"
        );
        let (headers, input) = server.join().unwrap();
        assert!(headers.starts_with("POST /v1/responses "));
        assert!(
            headers
                .to_ascii_lowercase()
                .contains(&format!("authorization: bearer {key}"))
        );
        assert_eq!(input["model"], model);
        assert!(input["input"].to_string().contains(prompt));
        assert_eq!(
            input["input"]
                .to_string()
                .contains("Mensaje inicial de OpenAI"),
            provider == Provider::OpenAi
        );
        assert!(!input.to_string().contains(key));
    }
    assert!(!root.join("cli-home/auth.json").exists());
}
