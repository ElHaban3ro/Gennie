use reqwest::StatusCode;
use serde_json::Value;
use std::{io::Read, time::Duration};

pub(super) const MAX_BYTES: u64 = 1024 * 1024;

pub(super) enum Failure {
    Unavailable,
    Unconfirmed,
    InvalidResponse,
}

pub(super) struct Reply {
    pub status: StatusCode,
    pub body: Option<Value>,
}

pub(super) fn post(endpoint: &str, key: &str, body: String) -> Result<Reply, Failure> {
    send(prepare(endpoint, key, body)?)
}

pub(super) fn prepare(
    endpoint: &str,
    key: &str,
    body: String,
) -> Result<reqwest::blocking::RequestBuilder, Failure> {
    let client = reqwest::blocking::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .timeout(Duration::from_secs(30))
        .build()
        .map_err(|_| Failure::Unavailable)?;
    Ok(client
        .post(endpoint)
        .bearer_auth(key)
        .header("Content-Type", "application/json")
        .body(body))
}

pub(super) fn send(request: reqwest::blocking::RequestBuilder) -> Result<Reply, Failure> {
    let response = request.send().map_err(|error| {
        if error.is_connect() || error.is_builder() {
            Failure::Unavailable
        } else {
            Failure::Unconfirmed
        }
    })?;
    let status = response.status();
    if response.content_length().is_some_and(|n| n > MAX_BYTES) {
        return Ok(Reply { status, body: None });
    }
    let mut bytes = Vec::new();
    if response
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return if status.is_success() {
            Err(Failure::Unconfirmed)
        } else {
            Ok(Reply { status, body: None })
        };
    }
    let body = (bytes.len() as u64 <= MAX_BYTES)
        .then(|| serde_json::from_slice(&bytes).ok())
        .flatten();
    if body.is_none() && status.is_success() {
        return Err(Failure::InvalidResponse);
    }
    Ok(Reply { status, body })
}
