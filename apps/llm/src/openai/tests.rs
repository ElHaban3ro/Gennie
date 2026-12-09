use super::*;
use serde_json::Value;
use std::{
    io::{BufRead, BufReader, ErrorKind, Write},
    net::TcpListener,
    thread,
    time::Instant,
};

#[test]
fn posts_to_responses_and_collects_text_and_usage() {
    let response = exchange(
        "200 OK",
        &json!({
            "status": "completed",
            "output": [
                {"type": "reasoning", "summary": []},
                {"type": "message", "content": [
                    {"type": "output_text", "text": "Buenos "},
                    {"type": "output_text", "text": "días"}
                ]}
            ],
            "usage": {"input_tokens": 3, "output_tokens": 4, "total_tokens": 7}
        })
        .to_string(),
    )
    .unwrap();
    assert_eq!(response.text, "Buenos días");
    assert_eq!(response.usage.unwrap().total_tokens, 7);
    assert_eq!(ENDPOINT, "https://api.openai.com/v1/responses");
}

#[test]
fn provider_errors_hide_the_response_body() {
    let error = exchange("429 Too Many Requests", "fixture-private-body").unwrap_err();
    assert_eq!(error, Error::HttpStatus(429));
    assert_eq!(error.to_string(), "OpenAI rechazó la consulta (HTTP 429)");
    assert_eq!(exchange("200 OK", "{invalid"), Err(Error::InvalidResponse));
}

#[test]
fn rejects_missing_keys_and_invalid_requests_before_sending() {
    assert!(matches!(Client::new(None), Err(Error::MissingKey)));
    assert!(matches!(Client::new(Some(" ")), Err(Error::MissingKey)));
    assert!(matches!(
        Client::new(Some("invalid\nkey")),
        Err(Error::InvalidKey)
    ));
    let client = Client::new(Some("fixture-key")).unwrap();
    assert_eq!(
        client.generate_text("", "texto", 64),
        Err(Error::InvalidRequest)
    );
    assert_eq!(
        client.generate_text("fixture-model", "texto", 0),
        Err(Error::InvalidRequest)
    );
}

#[test]
fn does_not_treat_incomplete_refused_or_empty_output_as_success() {
    for (status, content, expected) in [
        (
            "incomplete",
            json!([{"type":"output_text", "text":"parcial"}]),
            Error::UnfinishedResponse,
        ),
        (
            "completed",
            json!([{"type":"refusal", "refusal":"detalle privado"}]),
            Error::Refused,
        ),
        ("completed", json!([]), Error::MissingText),
    ] {
        let response: ProviderResponse = serde_json::from_value(json!({
            "status": status,
            "output": [{"type": "message", "content": content}],
            "usage": null,
        }))
        .unwrap();
        assert_eq!(response.into_text(), Err(expected));
    }
}

fn exchange(status: &str, body: &str) -> Result<TextResponse, Error> {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let address = listener.local_addr().unwrap();
    let client = Client::with_endpoint(
        Some("fixture-key"),
        &format!("http://{address}/v1/responses"),
    )
    .unwrap();
    thread::scope(|scope| {
        let server = scope.spawn(|| {
            let deadline = Instant::now() + Duration::from_secs(5);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(error) if error.kind() == ErrorKind::WouldBlock && Instant::now() < deadline => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) => panic!("No llegó la consulta al servidor de prueba: {error}"),
                }
            };
            stream.set_nonblocking(false).unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            stream.set_write_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut request = BufReader::new(&mut stream);
            let mut line = String::new();
            request.read_line(&mut line).unwrap();
            assert_eq!(line, "POST /v1/responses HTTP/1.1\r\n");
            let mut headers = HeaderMap::new();
            loop {
                line.clear();
                assert_ne!(request.read_line(&mut line).unwrap(), 0);
                if line == "\r\n" {
                    break;
                }
                let (name, value) = line.split_once(':').unwrap();
                headers.insert(name.parse::<reqwest::header::HeaderName>().unwrap(), value.trim().parse().unwrap());
            }
            assert_eq!(headers[AUTHORIZATION], "Bearer fixture-key");
            assert_eq!(headers[CONTENT_TYPE], "application/json");
            let length = headers[reqwest::header::CONTENT_LENGTH].to_str().unwrap().parse().unwrap();
            let mut payload = vec![0; length];
            request.read_exact(&mut payload).unwrap();
            assert_eq!(serde_json::from_slice::<Value>(&payload).unwrap(), json!({
                "model": "fixture-model", "input": " texto ", "max_output_tokens": 64, "store": false,
            }));
            write!(stream, "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        });
        let response = client.generate_text("fixture-model", " texto ", 64);
        server.join().unwrap();
        response
    })
}
