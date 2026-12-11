use super::*;
use crate::{Model, ProactivityModule};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    sync::{Arc, Mutex, atomic::Ordering},
    thread::{self, JoinHandle},
    time::Duration,
};

fn profile() -> GuideSettings {
    GuideSettings {
        revision: 3,
        enabled: true,
        model: Model::Jev,
        personality: "Concisa".into(),
        instructions: "Aplica el criterio acordado".into(),
    }
}

fn options() -> Vec<ChoiceOption> {
    vec![
        ChoiceOption {
            value: "record".into(),
            description: "Guardar la novedad".into(),
        },
        ChoiceOption {
            value: "review".into(),
            description: "Pedir una revisión".into(),
        },
    ]
}

fn fixture(status: u16, body: Value) -> (String, JoinHandle<(String, Value)>) {
    fixture_reply(Some(status), body)
}

fn fixture_reply(status: Option<u16>, body: Value) -> (String, JoinHandle<(String, Value)>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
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
        let length: usize = headers
            .to_ascii_lowercase()
            .lines()
            .find_map(|line| line.strip_prefix("content-length:"))
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let mut data = vec![0; length];
        reader.read_exact(&mut data).unwrap();
        let payload = serde_json::from_slice(&data).unwrap();
        if let Some(status) = status {
            let response = body.to_string();
            write!(stream, "HTTP/1.1 {status} Fixture\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len()).unwrap();
        }
        (headers, payload)
    });
    (format!("http://{address}"), server)
}

#[test]
fn configured_models_route_choices_and_openai_predicate_advice() {
    for (model, provider, key, answer) in [
        (
            Model::OpenaiDecisions,
            DecisionProvider::OpenRouter,
            "router-fixture",
            json!({"answers":{(QUESTION):{"type":"choice","choice":"review"}}}),
        ),
        (
            Model::OpenaiLuna,
            DecisionProvider::OpenAi,
            "direct-fixture",
            json!({"answers":[{"name":QUESTION,"type":"choice","choice":"review"}]}),
        ),
    ] {
        let module = ProactivityModule::with_decision_keys(
            Some("router-fixture".into()),
            Some("direct-fixture".into()),
            Arc::new(move || Ok(GuideSettings { model, ..profile() })),
        );
        let controller = module.controller();
        controller.inner.enabled.store(true, Ordering::Release);
        let prepared = controller.prepare_monitoring_decision().unwrap();
        assert_eq!(prepared.provider(), provider);
        let (endpoint, server) = fixture(200, answer);
        let result = prepared
            .decide_at(
                &endpoint,
                json!({"body":"ficticio"}),
                "Criterio",
                &options(),
                || Ok(true),
            )
            .unwrap()
            .unwrap();
        let (headers, payload) = server.join().unwrap();
        assert!(
            headers
                .to_ascii_lowercase()
                .contains(&format!("authorization: bearer {key}"))
        );
        assert_eq!(payload["model"], model.id());
        assert_eq!(result.activity.model, model.id());
        assert_eq!(result.choice.as_deref(), Some("review"));
        let traces = controller
            .inner
            .traces
            .for_employee(gennie_employees::Role::Guide.id());
        let trace = serde_json::to_value(&traces[0]).unwrap();
        assert_eq!(trace["status"], "completed");
        let events = trace["events"].as_array().unwrap();
        assert!(
            events
                .iter()
                .any(|event| event["detail"]["text"] == "Criterio")
        );
        assert!(
            events
                .iter()
                .any(|event| event["detail"]["text"] == "Pedir una revisión")
        );
        assert!(!trace.to_string().contains("ficticio"));
        assert!(!trace.to_string().contains(key));

        if provider == DecisionProvider::OpenAi {
            let (endpoint, server) = fixture(
                200,
                json!({
                    "answers":[{"name":"useful","type":"predicate","probability":0.75}],
                    "model":"gpt-6-luna","usage":{"input_tokens":12}
                }),
            );
            let advice = controller
                .prepare()
                .unwrap()
                .evaluate_at(
                    &endpoint,
                    json!({"body":"ficticio"}),
                    json!({"useful":{"type":"noul","instructions":"¿Aporta información?"}}),
                )
                .unwrap();
            let (headers, payload) = server.join().unwrap();
            assert!(
                headers
                    .to_ascii_lowercase()
                    .contains("authorization: bearer direct-fixture")
            );
            assert_eq!(payload["questions"][0]["type"], "predicate");
            assert_eq!(payload["questions"][0]["name"], "useful");
            assert_eq!(
                advice["answers"]["useful"],
                json!({"type":"noul","noul":0.75})
            );
            assert_eq!(advice["usage"]["input_tokens"], 12);
        }
    }
}

#[test]
fn withdrawn_permission_sends_nothing_and_lost_response_stays_unconfirmed() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let endpoint = format!("http://{}", listener.local_addr().unwrap());
    let guide = prepared(DecisionProvider::OpenAi);
    let traces = guide.controller.inner.traces.clone();
    let denied = guide
        .decide_at(
            &endpoint,
            json!("Dato ficticio"),
            "Criterio",
            &options(),
            || Ok(false),
        )
        .unwrap();
    assert!(denied.is_none());
    let trace =
        serde_json::to_value(&traces.for_employee(gennie_employees::Role::Guide.id())[0]).unwrap();
    assert_eq!(trace["status"], "blocked");
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );

    let (endpoint, server) = fixture_reply(None, Value::Null);
    let lost = prepared(DecisionProvider::OpenAi)
        .decide_at(
            &endpoint,
            json!("Dato ficticio"),
            "Criterio",
            &options(),
            || Ok(true),
        )
        .unwrap()
        .unwrap();
    let (_, request) = server.join().unwrap();
    assert_eq!(request["input"], "Dato ficticio");
    assert_eq!(lost.choice, None);
    assert_eq!(lost.activity.status, DecisionStatus::Unconfirmed);
}

fn prepared(provider: DecisionProvider) -> PreparedDecision {
    let model = match provider {
        DecisionProvider::OpenAi => Model::OpenaiLuna,
        DecisionProvider::OpenRouter => Model::Jev,
    };
    let module = ProactivityModule::with_decision_keys(
        Some("router-fixture".into()),
        Some("openai-fixture".into()),
        Arc::new(move || Ok(GuideSettings { model, ..profile() })),
    );
    let controller = module.controller();
    controller.inner.enabled.store(true, Ordering::Release);
    controller.prepare_monitoring_decision().unwrap()
}

fn response(provider: DecisionProvider, mut answer: Value) -> Value {
    let mut usage =
        json!({"input_tokens":32,"output_tokens":0,"input_tokens_details":{"cached_tokens":8}});
    let answers = match provider {
        DecisionProvider::OpenAi => json!([answer]),
        DecisionProvider::OpenRouter => {
            answer.as_object_mut().unwrap().remove("name");
            usage["cost"] = json!(0.00001);
            json!({ "decision": answer })
        }
    };
    json!({ "model": format!("{}-fixture",provider.model()), "answers":answers,"usage":usage })
}

#[test]
fn both_providers_use_one_choice_and_their_own_credentials() {
    for (provider, path, token) in [
        (DecisionProvider::OpenAi, "/v1/decisions", "openai-fixture"),
        (
            DecisionProvider::OpenRouter,
            "/api/alpha/decisions",
            "router-fixture",
        ),
    ] {
        assert!(provider.endpoint().ends_with(path));
        let (endpoint, server) = fixture(
            200,
            response(
                provider,
                json!({"name": QUESTION, "type":"choice","choice":"review"}),
            ),
        );
        let decision = prepared(provider)
            .decide_at(
                &format!("{endpoint}{path}"),
                json!({"body":"dato ficticio"}),
                "Criterio de prueba",
                &options(),
                || Ok(true),
            )
            .unwrap()
            .unwrap();
        let (headers, payload) = server.join().unwrap();
        assert!(headers.starts_with(&format!("POST {path} HTTP/1.1")));
        assert!(
            headers
                .to_ascii_lowercase()
                .contains(&format!("authorization: bearer {token}\r\n"))
        );
        assert_eq!(payload["model"], provider.model());
        let question = match provider {
            DecisionProvider::OpenAi => {
                assert_eq!(payload["input"], r#"{"body":"dato ficticio"}"#);
                assert_eq!(payload["questions"].as_array().unwrap().len(), 1);
                assert_eq!(payload["questions"][0]["name"], QUESTION);
                assert_eq!(
                    payload["questions"][0]["choices"],
                    json!([
                        {"value":"record","description":"Guardar la novedad"},
                        {"value":"review","description":"Pedir una revisión"}
                    ])
                );
                &payload["questions"][0]
            }
            DecisionProvider::OpenRouter => {
                assert_eq!(payload["state"], r#"{"body":"dato ficticio"}"#);
                assert_eq!(payload["questions"].as_object().unwrap().len(), 1);
                assert_eq!(
                    payload["questions"][QUESTION]["criteria"],
                    json!({"record":"Guardar la novedad","review":"Pedir una revisión"})
                );
                &payload["questions"][QUESTION]
            }
        };
        assert_eq!(question["type"], "choice");
        let instructions = question["instructions"].as_str().unwrap();
        assert!(instructions.contains("Aplica el criterio acordado"));
        assert!(instructions.contains("Criterio de prueba"));
        assert_eq!(decision.choice.as_deref(), Some("review"));
        let activity = serde_json::to_value(&decision.activity).unwrap();
        assert_eq!(
            activity["provider"],
            if provider == DecisionProvider::OpenAi {
                "openai"
            } else {
                "openrouter"
            }
        );
        assert_eq!(activity["model"], provider.model());
        assert_eq!(
            activity["reported_model"],
            format!("{}-fixture", provider.model())
        );
        assert_eq!(activity["status"], "chosen");
        let usage = &activity["usage"];
        assert_eq!(usage["input_tokens"], 32);
        assert_eq!(usage["output_tokens"], 0);
        assert_eq!(usage["cached_input_tokens"], 8);
        if provider == DecisionProvider::OpenAi {
            assert!(usage["cost_reported"].is_null());
            assert!((usage["cost_estimated"].as_f64().unwrap() - 0.00000248).abs() < 1e-12);
        } else {
            assert_eq!(usage["cost_reported"], 0.00001);
            assert!(usage["cost_estimated"].is_null());
        }
    }
}

#[test]
fn both_providers_distinguish_invalid_answers_refusals_rejections_and_quota() {
    use DecisionStatus::*;
    for provider in [DecisionProvider::OpenAi, DecisionProvider::OpenRouter] {
        for (http, body, expected) in [
            (
                200,
                response(
                    provider,
                    json!({"name":QUESTION,"type":"choice","choice":"outside"}),
                ),
                InvalidResponse,
            ),
            (
                200,
                response(provider, json!({"name":QUESTION,"type":"refusal"})),
                Refused,
            ),
            (200, json!({"answers": []}), InvalidResponse),
            (
                401,
                json!({"error":{"message":"texto privado del proveedor"}}),
                ProviderRejected,
            ),
            (
                429,
                json!({"error":{"code":"rate_limit_exceeded"}}),
                RateLimited,
            ),
            (
                if provider == DecisionProvider::OpenAi {
                    429
                } else {
                    402
                },
                json!({"error":{"code":"credit_balance_exhausted"}}),
                QuotaExceeded,
            ),
        ] {
            let input_tokens = body["usage"]["input_tokens"].as_u64();
            let (endpoint, server) = fixture(http, body);
            let result = prepared(provider)
                .decide_at(&endpoint, json!("Prueba"), "Criterio", &options(), || {
                    Ok(true)
                })
                .unwrap()
                .unwrap();
            server.join().unwrap();
            assert_eq!(result.choice, None);
            assert_eq!(result.activity.status, expected);
            assert!(
                !serde_json::to_string(&result.activity)
                    .unwrap()
                    .contains("privado")
            );
            assert_eq!(result.activity.usage.input_tokens, input_tokens);
        }
    }
}

#[test]
fn missing_credentials_and_profile_changes_stop_before_sending() {
    let settings = Arc::new(Mutex::new(profile()));
    let source = settings.clone();
    let module = ProactivityModule::with_decision_keys(
        None,
        Some("openai-fixture".into()),
        Arc::new(move || Ok(source.lock().unwrap().clone())),
    );
    let controller = module.controller();
    assert!(matches!(
        controller.prepare_monitoring_decision(),
        Err(DecisionPreparationError::Unavailable)
    ));
    controller.inner.enabled.store(true, Ordering::Release);
    assert!(matches!(
        controller.prepare_monitoring_decision(),
        Err(DecisionPreparationError::MissingCredential(
            DecisionProvider::OpenRouter
        ))
    ));
    settings.lock().unwrap().model = Model::OpenaiLuna;
    let prepared = controller.prepare_monitoring_decision().unwrap();
    assert_eq!(prepared.revision(), 3);
    settings.lock().unwrap().revision = 4;
    assert!(
        prepared
            .decide_at(
                "http://127.0.0.1:9",
                json!("fixture"),
                "Criterio",
                &options(),
                || Ok(true),
            )
            .unwrap_err()
            .to_string()
            .contains("cambió")
    );
}

#[test]
fn duplicate_options_and_mismatched_questions_do_not_produce_a_choice() {
    let mut duplicate = options();
    duplicate[1].value = duplicate[0].value.clone();
    assert!(
        request(
            DecisionProvider::OpenAi,
            "gpt-6-luna",
            &profile(),
            json!({}),
            "Criterio",
            &duplicate
        )
        .is_err()
    );
    let (endpoint, server) = fixture(
        200,
        json!({"answers":[{"name":"other","type":"choice","choice":"review"}]}),
    );
    let result = prepared(DecisionProvider::OpenAi)
        .decide_at(&endpoint, json!({}), "Criterio", &options(), || Ok(true))
        .unwrap()
        .unwrap();
    server.join().unwrap();
    assert_eq!(result.choice, None);
    assert_eq!(result.activity.status, DecisionStatus::InvalidResponse);
}
