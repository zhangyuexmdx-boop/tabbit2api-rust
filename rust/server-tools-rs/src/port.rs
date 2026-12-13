//! The Rust port of `src/server-tools.js`.
//!
//! The three pure definition helpers are ported; `executeServerToolUse` stays in JS
//! because it performs network I/O and spawns code-execution processes.

#![forbid(unsafe_code)]

use crate::js;
use serde_json::{Map, Value};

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

/// JS `String.prototype.trim`.
fn js_trim(value: &str) -> &str {
    value.trim_matches(js_whitespace)
}

fn matches_type(value: &str, base: &str) -> bool {
    let Some(rest) = value.strip_prefix(base) else {
        return false;
    };
    if rest.is_empty() {
        return true;
    }
    match rest.strip_prefix('_') {
        Some(digits) => !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()),
        None => false,
    }
}

fn canonical_type(value: &Value) -> Option<&'static str> {
    let Value::String(text) = value else {
        return None;
    };
    let trimmed = js_trim(text);
    ["web_search", "web_fetch", "code_execution"]
        .into_iter()
        .find(|name| matches_type(trimmed, name))
}

fn property_or_undefined(value: &Value, key: &str) -> Value {
    match value {
        Value::Object(map) => map.get(key).cloned().unwrap_or_else(js::undefined),
        _ => js::undefined(),
    }
}

/// Port of `canonicalizeServerToolType` (`src/server-tools.js:22`).
pub fn canonicalize_server_tool_type(tool_type: Value) -> Result<Value, String> {
    Ok(match canonical_type(&tool_type) {
        Some(name) => Value::String(name.to_string()),
        None => Value::Null,
    })
}

/// Port of `isRecognizedServerToolType` (`src/server-tools.js:37`).
pub fn is_recognized_server_tool_type(tool_type: Value) -> Result<Value, String> {
    Ok(Value::Bool(canonical_type(&tool_type).is_some()))
}

/// Port of `normalizeServerToolDefinition` (`src/server-tools.js:41`).
pub fn normalize_server_tool_definition(tool: Value) -> Result<Value, String> {
    let tool_type = property_or_undefined(&tool, "type");
    let Some(canonical) = canonical_type(&tool_type) else {
        return Ok(Value::Null);
    };

    let name_value = property_or_undefined(&tool, "name");
    let name = match &name_value {
        Value::String(text) if !js_trim(text).is_empty() => js_trim(text).to_string(),
        _ => canonical.to_string(),
    };

    let description = match property_or_undefined(&tool, "description") {
        Value::String(text) => js_trim(&text).to_string(),
        _ => String::new(),
    };

    let mut out = Map::new();
    out.insert("kind".into(), Value::from("server"));
    out.insert("canonicalType".into(), Value::from(canonical));
    out.insert("type".into(), tool_type);
    out.insert("name".into(), Value::String(name));
    out.insert("description".into(), Value::String(description));
    Ok(Value::Object(out))
}
