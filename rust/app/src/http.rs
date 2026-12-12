//! The front door's HTTP helpers, ported from `src/http-utils.js`.

use axum::extract::{Request, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

use crate::original;

/// `src/gateway-app.js:889`: the key, or the public example one.
pub fn api_key() -> String {
    std::env::var("TABBIT_API_KEY").unwrap_or_else(|_| "sk-tabbit-local".into())
}

/// `src/http-utils.js:26`, `^Bearer\s+(.+)$` and then a trim.
pub fn bearer_token(headers: &HeaderMap) -> String {
    let Some(value) = headers
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
    else {
        return String::new();
    };
    let Some((scheme, rest)) = value.trim().split_once(|c: char| c.is_whitespace()) else {
        return String::new();
    };
    if !scheme.eq_ignore_ascii_case("bearer") {
        return String::new();
    }
    rest.trim().to_string()
}

/// `src/http-utils.js:36`.
pub fn anthropic_api_key(headers: &HeaderMap) -> String {
    headers
        .get("x-api-key")
        .and_then(|value| value.to_str().ok())
        .map(|value| value.trim().to_string())
        .unwrap_or_default()
}

/// `src/http-utils.js:59`.
pub fn authorized(headers: &HeaderMap, api_key: &str) -> bool {
    bearer_token(headers) == api_key || anthropic_api_key(headers) == api_key
}

/// `src/http-utils.js:41`.
pub fn anthropic_request(headers: &HeaderMap, path: &str) -> bool {
    present(headers, "anthropic-version")
        || present(headers, "x-api-key")
        || path == "/v1/messages"
        || path == "/v1/messages/count_tokens"
        || path.starts_with("/v1/models/")
}

/// A header whose value is not the empty string, which is falsy in JS.
pub fn present(headers: &HeaderMap, name: &str) -> bool {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| !value.is_empty())
}

/// `src/http-utils.js:106`.
pub fn authentication_error(anthropic: bool) -> Response {
    let message = "Missing or invalid API key.";
    if anthropic {
        return (
            StatusCode::UNAUTHORIZED,
            [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
            json!({"type": "error", "error": {"type": "authentication_error", "message": message}})
                .to_string(),
        )
            .into_response();
    }

    (
        StatusCode::UNAUTHORIZED,
        [
            (header::CONTENT_TYPE, "application/json; charset=utf-8"),
            (
                header::WWW_AUTHENTICATE,
                "Bearer realm=\"tabbit-local-gateway\"",
            ),
        ],
        json!({"error": {"message": message, "type": "authentication_error"}}).to_string(),
    )
        .into_response()
}

/// The catalog the original reads from Tabbit, which the Rust side has no bridge for.
pub async fn fetch_raw_models(headers: &HeaderMap) -> Result<Value, String> {
    let original = original::running().ok_or_else(|| "the original is not running".to_string())?;
    original.get_json("/__rust/raw-models", headers).await
}

/// Answers with the original's own answer for this request.
pub async fn proxy(req: Request) -> Response {
    let Some(original) = original::running() else {
        return (
            StatusCode::BAD_GATEWAY,
            "front door: the original is not running",
        )
            .into_response();
    };
    original::proxy(State(original), req).await
}
