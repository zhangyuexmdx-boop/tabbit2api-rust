//! Glue from the front door to `openai-chat-rs`: `POST /v1/chat/completions`, the route
//! `src/gateway-app.js:1026` answers. Rust owns the authentication, the shaping and the error
//! mapping; the session itself is not ported, so the original runs it through `/__rust/session`
//! with `x-rust-route: chat` and returns both the session and the normalized request.

use std::collections::HashMap;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header, request::Parts};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};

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

    // The original writes the stream straight to `res`; `streamChatCompletionResponse` is not on
    // the hot path, so streaming stays with the original.
    if truthy(read(&request_body, "stream")) {
        return proxy(parts, bytes).await;
    }

    // See `openai_responses`: an attachment the original rejects is a 400, not a failed session.
    if let Err(message) =
        attachments_rs::port::collect_chat_attachments(read(&request_body, "messages").clone())
    {
        return openai_error(400, &message, "invalid_request_error", HeaderMap::new());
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
