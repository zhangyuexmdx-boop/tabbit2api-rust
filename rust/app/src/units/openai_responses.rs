//! Glue from the front door to `openai-responses-rs`: `POST /v1/responses`, the route
//! `src/gateway-app.js:303` answers. Rust owns the authentication, the empty-prompt check and the
//! shaping; the session itself is not ported, so the original runs it through `/__rust/session`.

use std::collections::HashMap;

use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode, header, request::Parts};
use axum::response::{IntoResponse, Response};
use serde_json::{Map, Value, json};

use crate::http;
use crate::original;

const PRIORITY: &str = "tabbit/priority";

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

    // `src/gateway-app.js:322` writes the stream straight to `res`, and its shaping
    // (`streamTextResponse`) is not ported, so that path stays with the original.
    if truthy(read(&request_body, "stream")) {
        return proxy(parts, bytes).await;
    }

    // The original validates attachments while normalizing, and a rejection comes back as its
    // own 400 answer. Validating here keeps that status and message instead of the 502 the
    // envelope below would report for a session call that itself failed.
    if let Err(message) =
        attachments_rs::port::collect_open_ai_attachments(read(&request_body, "input").clone())
    {
        return openai_error(400, &message, "invalid_request_error", HeaderMap::new());
    }

    let session = match session(&headers, &bytes).await {
        Ok(value) => value,
        Err(_) => return proxy(parts, bytes).await,
    };

    if truthy(read(&session, "empty")) {
        return openai_error(
            400,
            "No prompt text or attachments were found in the request body.",
            "invalid_request_error",
            HeaderMap::new(),
        );
    }

    // `src/gateway-app.js:389`: the source returns without writing anything.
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
            error_type_for_result(&session),
            error_headers_for_result(&session),
        );
    }

    let result_text = content_blocks_to_text(&session);
    let response_body = with_metadata(&request_body, &session);
    let model = model_value(&session, &request_body);

    match openai_responses_rs::port::build_text_response(
        response_body,
        Value::String(result_text.clone()),
        model,
    ) {
        Ok(mut shaped) => {
            apply_session_result(&mut shaped, &session, &result_text);
            json_response(200, shaped)
        }
        Err(_) => proxy(parts, bytes).await,
    }
}

/// Adds function_call output items and the session's real usage to the shaped response. The
/// text-only shaper drops tool calls, which would break every agent tool loop on `/v1/responses`.
fn apply_session_result(shaped: &mut Value, session: &Value, result_text: &str) {
    let blocks = session
        .get("content_blocks")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut tool_items = Vec::new();
    for (index, block) in blocks.iter().enumerate() {
        if block.get("type").and_then(Value::as_str) != Some("tool_use") {
            continue;
        }
        let call_id = block
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let name = block
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let arguments = block
            .get("input")
            .cloned()
            .unwrap_or_else(|| json!({}))
            .to_string();
        let item_id = if call_id.is_empty() {
            format!("fc_{index}")
        } else {
            format!("fc_{call_id}")
        };
        tool_items.push(json!({
            "id": item_id,
            "type": "function_call",
            "status": "completed",
            "call_id": call_id,
            "name": name,
            "arguments": arguments,
        }));
    }

    let mut output = Vec::new();
    let has_tools = !tool_items.is_empty();
    if !result_text.is_empty() || !has_tools {
        let existing = shaped
            .get("output")
            .and_then(Value::as_array)
            .and_then(|items| items.first())
            .cloned();
        let message = existing.unwrap_or_else(|| {
            json!({
                "id": "msg_tabbit",
                "type": "message",
                "role": "assistant",
                "status": "completed",
                "content": [{
                    "type": "output_text",
                    "text": result_text,
                    "annotations": [],
                }],
            })
        });
        output.push(message);
    }
    output.extend(tool_items);

    let usage = session
        .get("usage_estimate")
        .cloned()
        .unwrap_or(Value::Null);
    if let Value::Object(map) = shaped {
        map.insert("output".to_string(), Value::Array(output));
        map.insert(
            "usage".to_string(),
            json!({
                "input_tokens": usage.get("input_tokens").and_then(Value::as_u64).unwrap_or(0),
                "output_tokens": usage.get("output_tokens").and_then(Value::as_u64).unwrap_or(0),
                "total_tokens": usage.get("total_tokens").and_then(Value::as_u64).unwrap_or(0),
            }),
        );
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

/// The session the original would run for this body.
async fn session(headers: &HeaderMap, bytes: &[u8]) -> Result<Value, String> {
    let Some(original) = original::running() else {
        return Err("the original is not running".into());
    };
    original
        .post_json("/__rust/session", headers, bytes.to_vec())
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

/// `body.model || "tabbit/priority"`, keeping the original's value when it is truthy.
fn model_value(session: &Value, body: &Value) -> Value {
    let selected = read(session, "selected_model");
    if truthy(selected) {
        return selected.clone();
    }
    let requested = read(body, "model");
    if truthy(&requested) {
        return requested.clone();
    }
    Value::String(PRIORITY.into())
}

/// `src/gateway-app.js:411`: `responseBody` is the request with its `metadata` replaced.
fn with_metadata(body: &Value, session: &Value) -> Value {
    let mut out = match body {
        Value::Object(object) => object.clone(),
        _ => Map::new(),
    };
    let mut metadata = match read(body, "metadata") {
        // `normalizeRequestMetadata`: an object that is not an array.
        Value::Object(object) => object.clone(),
        _ => Map::new(),
    };
    metadata.insert(
        "requested_model_alias".into(),
        model_value(&Value::Null, body),
    );
    metadata.insert(
        "attempted_models".into(),
        Value::String(attempted_models(session, body)),
    );
    metadata.insert(
        "fallback_happened".into(),
        Value::String(if truthy(read(session, "fallback_happened")) {
            "true".to_string()
        } else {
            "false".to_string()
        }),
    );
    out.insert("metadata".into(), Value::Object(metadata));
    Value::Object(out)
}

/// `(sessionResult.attemptedModels || [selectedModel || body.model]).join(",")`.
fn attempted_models(session: &Value, body: &Value) -> String {
    let attempted = read(session, "attempted_models");
    let items: Vec<Value> = match attempted {
        Value::Array(items) if truthy(attempted) => items.clone(),
        _ => vec![model_value(session, body)],
    };
    let mut joined = String::new();
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            joined.push(',');
        }
        joined.push_str(&js_join_string(item));
    }
    joined
}

/// An element of `Array.prototype.join`: `null` and `undefined` contribute nothing.
fn js_join_string(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        Value::Bool(flag) => if *flag { "true" } else { "false" }.into(),
        _ => String::new(),
    }
}

/// `contentBlocksToText` (`src/session-core.js:769`).
fn content_blocks_to_text(session: &Value) -> String {
    let blocks = match read(session, "content_blocks") {
        Value::Array(items) => items.clone(),
        _ => return String::new(),
    };
    let mut parts: Vec<String> = Vec::new();
    for block in &blocks {
        if read(block, "type").as_str() == Some("text")
            && let Value::String(text) = read(block, "text")
        {
            parts.push(text.clone());
        }
    }
    parts.join("\n\n").trim().to_string()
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
fn error_type_for_result(session: &Value) -> &'static str {
    let error = error_field(session, "error");
    let failure = error_field(session, "failure_reason");

    if error == "cancelled" {
        return "cancelled";
    }
    if error == "login_required" || failure == "login_required" {
        return "authentication_error";
    }
    if error == "rate_limited" || failure == "rate_limited" {
        return "rate_limit_error";
    }
    if error == "prompt_too_large" || error == "invalid_request" {
        return "invalid_request_error";
    }
    if error == "upstream_error" {
        return "upstream_error";
    }
    "api_error"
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
    // `Number(result.retryAfterMs || 30_000)`.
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
