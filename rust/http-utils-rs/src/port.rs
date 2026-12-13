//! The Rust port of `src/http-utils.js`.
//!
//! Response-writing helpers stay in JS because they call methods on a live Node `res`.
//! This crate ports the five pure request helpers: bearer key extraction, Anthropic key
//! extraction, request sniffing, pathname normalization and authorization.

#![forbid(unsafe_code)]

use crate::js;
use serde_json::{Map, Value};
use url::Url;

fn js_type_error_null(key: &str) -> String {
    format!("TypeError: Cannot read properties of null (reading '{key}')")
}

fn js_type_error_undefined(key: &str) -> String {
    format!("TypeError: Cannot read properties of undefined (reading '{key}')")
}

/// JS property read on `value[key]`; null/undefined receivers throw like V8.
fn property(value: &Value, key: &str) -> Result<Value, String> {
    match value {
        Value::Null => Err(js_type_error_null(key)),
        Value::Object(map) if js::is_undefined(value) => Err(js_type_error_undefined(key)),
        Value::Object(map) => Ok(map.get(key).cloned().unwrap_or_else(js::undefined)),
        _ => Ok(js::undefined()),
    }
}

fn js_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|x| x != 0.0 && !x.is_nan()).unwrap_or(false),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) => true,
        Value::Object(_) => !js::is_undefined(value),
    }
}

fn js_string(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => js::number_to_string(n.as_f64().unwrap_or(0.0)),
        Value::Array(items) => items.iter().map(js_string).collect::<Vec<_>>().join(","),
        Value::Object(_) => {
            if js::is_undefined(value) {
                "undefined".to_string()
            } else {
                "[object Object]".to_string()
            }
        }
    }
}

/// JS `\s` (with the Unicode spaces V8 accepts).
fn js_whitespace(c: char) -> bool {
    matches!(
        c,
        ' ' | '\t' | '\n' | '\u{0b}' | '\u{0c}' | '\r' | '\u{00a0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202f}'
                | '\u{205f}'
                | '\u{3000}'
                | '\u{feff}'
    )
}

fn js_trim(value: &str) -> &str {
    value.trim_matches(|c: char| js_whitespace(c))
}

fn is_line_terminator(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// `/^Bearer\s+(.+)$/i` against a string, returning the trimmed capture.
fn match_bearer(authorization: &str) -> Option<String> {
    let chars: Vec<char> = authorization.chars().collect();
    if chars.len() < 7 {
        return None;
    }
    let prefix: String = chars[..6].iter().collect();
    if !prefix.eq_ignore_ascii_case("Bearer") {
        return None;
    }
    let mut index = 6;
    let mut spaces = 0;
    while index < chars.len() && js_whitespace(chars[index]) {
        index += 1;
        spaces += 1;
    }
    if spaces == 0 {
        return None;
    }
    let rest: Vec<char> = chars[index..].to_vec();
    // JS `$` (no `m` flag) only matches at the end of the input, unlike PCRE.
    if rest.is_empty() || rest.iter().any(|c| is_line_terminator(*c)) {
        return None;
    }
    let captured: String = rest.into_iter().collect();
    Some(js_trim(&captured).to_string())
}

/// Port of `extractBearerToken` (`src/http-utils.js:60`).
pub fn extract_bearer_token(req: serde_json::Value) -> Result<serde_json::Value, String> {
    let headers = property(&req, "headers")?;
    let authorization = property(&headers, "authorization")?;
    match authorization {
        Value::String(text) => Ok(Value::String(match_bearer(&text).unwrap_or_default())),
        _ => Ok(Value::String(String::new())),
    }
}

/// Port of `extractAnthropicApiKey` (`src/http-utils.js:70`).
pub fn extract_anthropic_api_key(req: serde_json::Value) -> Result<serde_json::Value, String> {
    let headers = property(&req, "headers")?;
    let header = property(&headers, "x-api-key")?;
    match header {
        Value::String(text) => Ok(Value::String(js_trim(&text).to_string())),
        _ => Ok(Value::String(String::new())),
    }
}

/// `new URL(req.url || "/", "http://127.0.0.1").pathname`, then undo a doubled `v1`.
fn pathname_of(req: &Value) -> Result<String, String> {
    let raw = property(req, "url")?;
    let input = if js_truthy(&raw) {
        js_string(&raw)
    } else {
        "/".to_string()
    };
    let base = Url::parse("http://127.0.0.1").map_err(|e| format!("TypeError: {e}"))?;
    let joined = base
        .join(&input)
        .map_err(|_| "TypeError: Invalid URL".to_string())?;
    let mut path = joined.path().to_string();
    if path.starts_with("/v1/v1/") {
        path = format!("/v1/{}", &path["/v1/v1/".len()..]);
    }
    Ok(path)
}

/// Port of `isAnthropicRequest` (`src/http-utils.js:75`).
pub fn is_anthropic_request(req: serde_json::Value) -> Result<serde_json::Value, String> {
    let path = pathname_of(&req)?;
    let headers = property(&req, "headers")?;
    let version = property(&headers, "anthropic-version")?;
    let api_key = property(&headers, "x-api-key")?;
    let hit = js_truthy(&version)
        || js_truthy(&api_key)
        || path == "/v1/messages"
        || path == "/v1/messages/count_tokens"
        || path.starts_with("/v1/models/");
    Ok(Value::Bool(hit))
}

/// Port of `normalizedPathname` (`src/http-utils.js:86`).
pub fn normalized_pathname(req: serde_json::Value) -> Result<serde_json::Value, String> {
    Ok(Value::String(pathname_of(&req)?))
}

/// Port of `isAuthorized` (`src/http-utils.js:93`).
pub fn is_authorized(
    req: serde_json::Value,
    api_key: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let bearer = extract_bearer_token(req.clone())?;
    let anthropic = extract_anthropic_api_key(req)?;
    let expected = match &api_key {
        Value::String(text) => text,
        _ => return Ok(Value::Bool(false)),
    };
    let matches = |candidate: &Value| matches!(candidate, Value::String(text) if text == expected);
    Ok(Value::Bool(matches(&bearer) || matches(&anthropic)))
}

#[allow(dead_code)]
fn empty_object() -> Value {
    Value::Object(Map::new())
}
