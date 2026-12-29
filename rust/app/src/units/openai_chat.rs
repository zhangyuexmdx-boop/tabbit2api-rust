//! Glue from the front door to `openai-chat-rs`: `POST /v1/chat/completions`, the route
//! `src/gateway-app.js:1026` answers. Rust owns the authentication, the shaping and the error
//! mapping; the session itself is not ported, so the original runs it through `/__rust/session`
//! with `x-rust-route: chat` and returns both the session and the normalized request.

use std::collections::HashMap;
use std::convert::Infallible;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::body::{Body, Bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header, request::Parts};
use axum::response::{IntoResponse, Response};
use futures_util::stream;
use serde_json::{Map, Value, json};
use tokio::sync::mpsc;

use crate::http;
use crate::original;

pub async fn handle(_route: &str, _params: HashMap<String, String>, req: Request) -> Response {
    let headers = req.headers().clone();
    if !http::authorized(&headers, &http::api_key()) {
        return http::authentication_error(false);
    }

    let (parts, body) = req.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, 64 * 1024 * 1024).await else {
        return proxy(parts, Vec::new()).await;
    };
    let bytes = bytes.to_vec();
    let request_body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Object(Map::new()));

    // See `openai_responses`: an attachment the original rejects is a 400, not a failed session.
    let attachment_list = match attachments_rs::port::collect_chat_attachments(
        read(&request_body, "messages").clone(),
    ) {
        Ok(list) => list,
        Err(message) => {
            return openai_error(400, &message, "invalid_request_error", HeaderMap::new());
        }
    };

    // Text streaming is shaped here: the session still runs in the original, but the SSE frames
    // (role chunk, 10s keep-alive, answer chunks) come from the front door. Attachment streams
    // need the page uploader, so they stay proxied.
    if truthy(read(&request_body, "stream")) {
        let has_attachments = attachment_list
            .as_array()
            .is_some_and(|items| !items.is_empty());
        if !has_attachments {
            if let Some(original) = original::running() {
                let _ = original.ensure_alive().await;
                let public_model = read(&request_body, "model")
                    .as_str()
                    .filter(|model| !model.is_empty())
                    .unwrap_or("tabbit/priority")
                    .to_string();
                let include_usage = truthy(read(
                    read(&request_body, "stream_options"),
                    "include_usage",
                ));
                return stream_chat(headers, bytes.clone(), public_model, include_usage)
                    .await;
            }
        }
        return proxy(parts, bytes).await;
    }

    let session = match session(&headers, &bytes).await {
        Ok(value) => value,
        Err(_) => return proxy(parts, bytes).await,
    };

    if let Value::Object(rejected) = read(&session, "rejected") {
        let status = rejected
            .get("status")
            .and_then(Value::as_u64)
            .and_then(|value| u16::try_from(value).ok())
            .unwrap_or(400);
        let message = match rejected.get("message") {
            Some(Value::String(text)) if !text.is_empty() => text.clone(),
            _ => "Invalid request.".to_string(),
        };
        let kind = match rejected.get("type") {
            Some(Value::String(text)) if !text.is_empty() => text.clone(),
            _ => "invalid_request_error".to_string(),
        };
        return openai_error(status, &message, &kind, HeaderMap::new());
    }

    // `src/gateway-app.js:526`: the source returns without writing anything.
    if truthy(read(&session, "aborted")) || read(&session, "error").as_str() == Some("cancelled") {
        return (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
        )
            .into_response();
    }

    if !truthy(read(&session, "ok")) {
        let detail = match read(&session, "detail") {
            Value::String(text) if !text.is_empty() => text.clone(),
            _ => "Tabbit bridge request failed.".to_string(),
        };
        return openai_error(
            status_code_for_result(&session),
            &detail,
            &error_type_for_result(&session),
            error_headers_for_result(&session),
        );
    }

    let normalized = read(&session, "normalized").clone();
    match openai_chat_rs::port::build_chat_completion_response(normalized, session.clone()) {
        Ok(shaped) => json_response(200, shaped),
        Err(_) => proxy(parts, bytes).await,
    }
}

/// Sends the request to the original and passes its answer through.
async fn proxy(parts: Parts, bytes: Vec<u8>) -> Response {
    let Some(original) = original::running() else {
        return (
            StatusCode::BAD_GATEWAY,
            "front door: the original is not running",
        )
            .into_response();
    };
    original::proxy(
        State(original),
        Request::from_parts(parts, Body::from(bytes)),
    )
    .await
}

const STREAM_PING: &[u8] = b": keep-alive\n\n";
const STREAM_DONE: &[u8] = b"data: [DONE]\n\n";

fn sse_json(payload: Value) -> Bytes {
    Bytes::from(format!("data: {payload}\n\n"))
}

fn unix_millis() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis())
}

fn unix_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// Splits on character boundaries so a multi-byte glyph never breaks a JSON chunk.
fn chunk_by_chars(text: &str, limit: usize) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut current = String::new();
    let mut count = 0;
    for character in text.chars() {
        current.push(character);
        count += 1;
        if count >= limit {
            chunks.push(std::mem::take(&mut current));
            count = 0;
        }
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

async fn send_chunk(
    tx: &mpsc::Sender<Result<Bytes, Infallible>>,
    base: &Value,
    delta: Value,
    finish: Value,
) -> bool {
    let mut payload = base.clone();
    if let Value::Object(map) = &mut payload {
        map.insert(
            "choices".to_string(),
            Value::Array(vec![json!({
                "index": 0,
                "delta": delta,
                "logprobs": null,
                "finish_reason": finish,
            })]),
        );
    }
    tx.send(Ok(sse_json(payload))).await.is_ok()
}

fn stream_error_payload(session: &Value) -> Value {
    let detail = read(session, "detail")
        .as_str()
        .filter(|text| !text.is_empty())
        .unwrap_or("Tabbit bridge request failed.");
    json!({"error": {"message": detail, "type": error_type_for_result(session)}})
}

/// Shapes chat-completions SSE around the original's finished session, so one forwarding layer
/// (the original's own SSE writer) is gone for every text request.
async fn stream_chat(
    headers: HeaderMap,
    bytes: Vec<u8>,
    public_model: String,
    include_usage: bool,
) -> Response {
    let (tx, rx) = mpsc::channel::<Result<Bytes, Infallible>>(16);
    tokio::spawn(async move {
        let id = format!("chatcmpl_{}", unix_millis());
        let created = unix_seconds();
        let role = json!({
            "id": id,
            "object": "chat.completion.chunk",
            "created": created,
            "model": public_model,
            "choices": [{
                "index": 0,
                "delta": {"role": "assistant"},
                "logprobs": null,
                "finish_reason": null,
            }],
        });
        if tx.send(Ok(sse_json(role))).await.is_err() {
            return;
        }

        let mut ping = tokio::time::interval(Duration::from_secs(10));
        ping.tick().await;
        let session = tokio::select! {
            result = session(&headers, &bytes) => Some(result),
            _ = tx.closed() => None,
            _ = async {
                loop {
                    ping.tick().await;
                    if tx.send(Ok(Bytes::from_static(STREAM_PING))).await.is_err() {
                        break;
                    }
                }
            } => None,
        };

        let session = match session {
            Some(Ok(value)) => value,
            Some(Err(message)) => {
                let payload = json!({
                    "error": {
                        "message": format!("front door: the original did not answer: {message}"),
                        "type": "upstream_error",
                    },
                });
                let _ = tx.send(Ok(sse_json(payload))).await;
                let _ = tx.send(Ok(Bytes::from_static(STREAM_DONE))).await;
                return;
            }
            None => return,
        };

        if let Value::Object(rejected) = read(&session, "rejected") {
            let message = rejected
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("Invalid request.");
            let kind = rejected
                .get("type")
                .and_then(Value::as_str)
                .unwrap_or("invalid_request_error");
            let payload = json!({"error": {"message": message, "type": kind}});
            let _ = tx.send(Ok(sse_json(payload))).await;
            let _ = tx.send(Ok(Bytes::from_static(STREAM_DONE))).await;
            return;
        }

        if truthy(read(&session, "aborted")) || error_field(&session, "error") == "cancelled" {
            return;
        }

        if !truthy(read(&session, "ok")) {
            let _ = tx.send(Ok(sse_json(stream_error_payload(&session)))).await;
            let _ = tx.send(Ok(Bytes::from_static(STREAM_DONE))).await;
            return;
        }

        let model = read(&session, "selectedModel")
            .as_str()
            .filter(|text| !text.is_empty())
            .unwrap_or(&public_model)
            .to_string();
        let blocks = read(&session, "contentBlocks")
            .as_array()
            .cloned()
            .unwrap_or_default();
        let text = blocks
            .iter()
            .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n\n");
        let text = text.trim().to_string();
        let tool_calls: Vec<Value> = blocks
            .iter()
            .filter(|block| block.get("type").and_then(Value::as_str) == Some("tool_use"))
            .enumerate()
            .map(|(index, block)| {
                json!({
                    "index": index,
                    "id": block.get("id").and_then(Value::as_str).unwrap_or(""),
                    "type": "function",
                    "function": {
                        "name": block.get("name").and_then(Value::as_str).unwrap_or(""),
                        "arguments": block
                            .get("input")
                            .cloned()
                            .unwrap_or(Value::Object(Map::new()))
                            .to_string(),
                    },
                })
            })
            .collect();
        let stop_reason = read(&session, "stopReason")
            .as_str()
            .unwrap_or("end_turn");
        let finish_reason = if !tool_calls.is_empty() {
            "tool_calls"
        } else if stop_reason == "max_tokens" || stop_reason == "length" {
            "length"
        } else {
            "stop"
        };
        let usage = json!({
            "prompt_tokens": read(read(&session, "usageEstimate"), "input_tokens")
                .as_u64()
                .unwrap_or(0),
            "completion_tokens": read(read(&session, "usageEstimate"), "output_tokens")
                .as_u64()
                .unwrap_or(0),
            "total_tokens": read(read(&session, "usageEstimate"), "total_tokens")
                .as_u64()
                .unwrap_or(0),
        });

        let base = json!({
            "id": id,
            "object": "chat.completion.chunk",
            "created": created,
            "model": model,
            "system_fingerprint": null,
        });

        if tool_calls.is_empty() {
            for piece in chunk_by_chars(&text, 80) {
                if !send_chunk(&tx, &base, json!({"content": piece}), Value::Null).await {
                    return;
                }
            }
            let _ = send_chunk(&tx, &base, json!({}), json!(finish_reason)).await;
        } else {
            if !send_chunk(&tx, &base, json!({"tool_calls": tool_calls}), Value::Null).await {
                return;
            }
            let _ = send_chunk(&tx, &base, json!({}), json!(finish_reason)).await;
        }
        if include_usage {
            let mut usage_chunk = base.clone();
            if let Value::Object(map) = &mut usage_chunk {
                map.insert("choices".to_string(), Value::Array(Vec::new()));
                map.insert("usage".to_string(), usage);
            }
            let _ = tx.send(Ok(sse_json(usage_chunk))).await;
        }
        let _ = tx.send(Ok(Bytes::from_static(STREAM_DONE))).await;
    });

    let body = Body::from_stream(stream::unfold(rx, |mut rx| async move {
        rx.recv().await.map(|item| (item, rx))
    }));
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, "text/event-stream; charset=utf-8")
        .header(header::CACHE_CONTROL, "no-cache")
        .header(header::CONNECTION, "keep-alive")
        .body(body)
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

/// The session the original would run for this body, normalized as chat completions.
async fn session(headers: &HeaderMap, bytes: &[u8]) -> Result<Value, String> {
    let Some(original) = original::running() else {
        return Err("the original is not running".into());
    };
    let mut headers = headers.clone();
    headers.insert("x-rust-route", HeaderValue::from_static("chat"));
    original
        .post_json("/__rust/session", &headers, bytes.to_vec())
        .await
}

fn read<'a>(value: &'a Value, key: &str) -> &'a Value {
    value.get(key).unwrap_or(&Value::Null)
}

fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        Value::Number(number) => number.as_f64().is_some_and(|x| x != 0.0 && !x.is_nan()),
        Value::String(text) => !text.is_empty(),
        _ => true,
    }
}

/// `statusCodeForResult` (`src/gateway-app.js:62`).
fn status_code_for_result(session: &Value) -> u16 {
    let error = error_field(session, "error");
    let failure = error_field(session, "failure_reason");

    if error == "cancelled" {
        return 499;
    }
    if error == "login_required" || failure == "login_required" {
        return 401;
    }
    if error == "rate_limited" || failure == "rate_limited" {
        return 429;
    }
    if error == "prompt_too_large" {
        return 413;
    }
    if error == "invalid_request" {
        return 400;
    }
    if error == "timeout" {
        return 504;
    }
    if error == "upstream_error" {
        return 502;
    }
    if failure == "upstream_unavailable" {
        return 503;
    }
    502
}

/// `openAiErrorTypeForResult` (`src/gateway-app.js:125`).
fn error_type_for_result(session: &Value) -> String {
    let error = error_field(session, "error");
    let failure = error_field(session, "failure_reason");

    if error == "cancelled" {
        return "cancelled".to_string();
    }
    if error == "login_required" || failure == "login_required" {
        return "authentication_error".to_string();
    }
    if error == "rate_limited" || failure == "rate_limited" {
        return "rate_limit_error".to_string();
    }
    if error == "prompt_too_large" || error == "invalid_request" {
        return "invalid_request_error".to_string();
    }
    if error == "upstream_error" {
        return "upstream_error".to_string();
    }
    "api_error".to_string()
}

fn error_field(session: &Value, name: &str) -> String {
    match read(session, name) {
        Value::String(text) => text.clone(),
        _ => String::new(),
    }
}

/// `errorHeadersForResult` (`src/gateway-app.js:98`).
fn error_headers_for_result(session: &Value) -> HeaderMap {
    let mut headers = HeaderMap::new();
    let error = error_field(session, "error");
    let failure = error_field(session, "failure_reason");
    if error != "rate_limited" && failure != "rate_limited" {
        return headers;
    }

    let retry = read(session, "retry_after_ms");
    let millis = if truthy(retry) {
        retry.as_f64().unwrap_or(f64::NAN)
    } else {
        30_000.0
    };
    let seconds = (millis / 1000.0).ceil().max(1.0);
    let value = if seconds.is_nan() {
        "NaN".to_string()
    } else {
        seconds.to_string()
    };
    if let Ok(value) = header::HeaderValue::from_str(&value) {
        headers.insert(header::RETRY_AFTER, value);
    }
    headers
}

/// `writeOpenAiError` (`src/http-utils.js:65`).
fn openai_error(status: u16, message: &str, kind: &str, mut headers: HeaderMap) -> Response {
    headers.insert(
        header::CONTENT_TYPE,
        header::HeaderValue::from_static("application/json; charset=utf-8"),
    );
    (
        StatusCode::from_u16(status).unwrap_or(StatusCode::BAD_GATEWAY),
        headers,
        json!({"error": {"message": message, "type": kind}}).to_string(),
    )
        .into_response()
}

/// `writeJson` (`src/http-utils.js:18`).
fn json_response(status: u16, payload: Value) -> Response {
    (
        StatusCode::from_u16(status).unwrap_or(StatusCode::OK),
        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
        payload.to_string(),
    )
        .into_response()
}
