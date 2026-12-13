//! The Rust port of `src/session-core.js`.
//!
//! Three pure helpers are ported: block text joining, thinking-effort resolution and the
//! structured envelope parser. The session runner, env-derived prompt builders and the
//! attachment-dependent normalizers stay in JS.

#![forbid(unsafe_code)]

mod pinned;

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

fn js_trim(value: &str) -> &str {
    value.trim_matches(js_whitespace)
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

fn get(value: &Value, key: &str) -> Value {
    match value {
        Value::Object(map) => map.get(key).cloned().unwrap_or_else(js::undefined),
        _ => Value::Null,
    }
}

fn is_nullish(value: &Value) -> bool {
    value.is_null() || js::is_undefined(value)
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

fn number_from_str(text: &str) -> f64 {
    let trimmed = js_trim(text);
    if trimmed.is_empty() {
        return 0.0;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower == "infinity" || lower == "+infinity" {
        return f64::INFINITY;
    }
    if lower == "-infinity" {
        return f64::NEG_INFINITY;
    }
    if let Some(hex) = lower.strip_prefix("0x") {
        return u64::from_str_radix(hex, 16)
            .map(|v| v as f64)
            .unwrap_or(f64::NAN);
    }
    if let Some(oct) = lower.strip_prefix("0o") {
        return u64::from_str_radix(oct, 8)
            .map(|v| v as f64)
            .unwrap_or(f64::NAN);
    }
    if let Some(bin) = lower.strip_prefix("0b") {
        return u64::from_str_radix(bin, 2)
            .map(|v| v as f64)
            .unwrap_or(f64::NAN);
    }
    trimmed.parse::<f64>().unwrap_or(f64::NAN)
}

fn js_number(value: &Value) -> f64 {
    match value {
        Value::Null => 0.0,
        Value::Bool(b) => {
            if *b {
                1.0
            } else {
                0.0
            }
        }
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => number_from_str(s),
        _ => f64::NAN,
    }
}

fn clean_text(value: &Value) -> String {
    match value {
        Value::String(s) => js_trim(s).to_string(),
        _ => String::new(),
    }
}

fn random_uuid() -> String {
    let mut bytes = [0u8; 16];
    for b in bytes.iter_mut() {
        *b = (pinned::random() * 256.0).floor() as u8;
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut hex = String::with_capacity(32);
    for &b in &bytes {
        hex.push(HEX[(b >> 4) as usize] as char);
        hex.push(HEX[(b & 15) as usize] as char);
    }
    hex
}

fn random_id(prefix: &str) -> String {
    format!("{prefix}_{}", random_uuid())
}

fn score_mojibake(text: &str) -> usize {
    let mut score = 0usize;
    for c in text.chars() {
        let code = c as u32;
        if (0x80..=0x9f).contains(&code) {
            score += 4;
        }
    }
    let chars: Vec<char> = text.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        let code = chars[index] as u32;
        if (0xa0..=0xff).contains(&code) {
            let start = index;
            while index < chars.len() {
                let code = chars[index] as u32;
                if !(0xa0..=0xff).contains(&code) {
                    break;
                }
                index += 1;
            }
            if index - start >= 2 {
                score += index - start;
            }
        } else {
            index += 1;
        }
    }
    score
}

fn repair_text_encoding(value: &Value) -> String {
    let text = match value {
        Value::String(s) => s.clone(),
        _ => String::new(),
    };
    if text.is_empty() {
        return String::new();
    }
    let original_score = score_mojibake(&text);
    if original_score == 0 {
        return text;
    }
    let bytes: Vec<u8> = text
        .encode_utf16()
        .map(|unit| (unit & 0xff) as u8)
        .collect();
    let decoded = String::from_utf8_lossy(&bytes).into_owned();
    let decoded_score = score_mojibake(&decoded);
    let replacements = decoded.chars().filter(|c| *c == '\u{fffd}').count();
    let allowed = std::cmp::max(2, original_score / 8);
    if !decoded.is_empty() && decoded_score < original_score && replacements <= allowed {
        decoded
    } else {
        text
    }
}

/// Port of `contentBlocksToText` (`src/session-core.js:791`).
pub fn content_blocks_to_text(blocks: serde_json::Value) -> Result<serde_json::Value, String> {
    let items = match &blocks {
        Value::Array(items) => items,
        Value::Null => {
            return Err("TypeError: Cannot read properties of null (reading 'filter')".to_string());
        }
        Value::Object(_) if js::is_undefined(&blocks) => {
            return Err(
                "TypeError: Cannot read properties of undefined (reading 'filter')".to_string(),
            );
        }
        _ => return Err("TypeError: blocks.filter is not a function".to_string()),
    };
    for block in items {
        if block.is_null() {
            return Err("TypeError: Cannot read properties of null (reading 'type')".to_string());
        }
        if js::is_undefined(block) {
            return Err(
                "TypeError: Cannot read properties of undefined (reading 'type')".to_string(),
            );
        }
    }
    let mut texts: Vec<String> = Vec::new();
    for block in items {
        let block_type = get(block, "type");
        let text = get(block, "text");
        if matches!(&block_type, Value::String(s) if s == "text") {
            texts.extend(text.as_str().map(|body| body.to_string()));
        }
    }
    let joined = texts.join("\n\n");
    Ok(Value::String(js_trim(&joined).to_string()))
}

/// Port of `resolveThinkingEffort` (`src/session-core.js:1155`).
pub fn resolve_thinking_effort(thinking: serde_json::Value) -> Result<serde_json::Value, String> {
    if !js_truthy(&thinking) {
        return Ok(Value::String(String::new()));
    }
    if let Value::String(text) = &thinking {
        return Ok(Value::String(js_trim(text).to_lowercase()));
    }
    if !matches!(thinking, Value::Object(_) | Value::Array(_)) {
        return Ok(Value::String(String::new()));
    }
    let kind = get(&thinking, "type");
    let disabled = get(&thinking, "disabled");
    if matches!(&kind, Value::String(s) if s == "disabled") || matches!(disabled, Value::Bool(true))
    {
        return Ok(Value::String("none".to_string()));
    }
    let mut effort = get(&thinking, "effort");
    if is_nullish(&effort) {
        effort = get(&thinking, "reasoning_effort");
    }
    if is_nullish(&effort) {
        effort = get(&thinking, "level");
    }
    if let Value::String(text) = &effort {
        let trimmed = js_trim(text);
        if !trimmed.is_empty() {
            return Ok(Value::String(trimmed.to_lowercase()));
        }
    }
    let mut budget_value = get(&thinking, "budget_tokens");
    if is_nullish(&budget_value) {
        budget_value = get(&thinking, "budgetTokens");
    }
    let budget = js_number(&budget_value);
    if budget.is_finite() && budget > 0.0 {
        let level = if budget <= 1024.0 {
            "low"
        } else if budget <= 4096.0 {
            "medium"
        } else if budget <= 16384.0 {
            "high"
        } else {
            "max"
        };
        return Ok(Value::String(level.to_string()));
    }
    let enabled = matches!(&kind, Value::String(s) if s == "enabled");
    Ok(Value::String(if enabled { "auto" } else { "" }.to_string()))
}

// ---- structured envelope ----------------------------------------------------------------

fn strip_json_tag(rest: &str) -> &str {
    if rest.len() >= 4 && rest[..4].eq_ignore_ascii_case("json") {
        &rest[4..]
    } else {
        rest
    }
}

fn extract_balanced_json(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let start = chars.iter().position(|c| *c == '{' || *c == '[')?;
    let open = chars[start];
    let close = if open == '{' { '}' } else { ']' };
    let mut depth = 0i32;
    let mut in_string = false;
    let mut escaped = false;
    for (offset, &ch) in chars.iter().enumerate().skip(start) {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        if ch == '"' {
            in_string = true;
        } else if ch == open {
            depth += 1;
        } else if ch == close {
            depth -= 1;
            if depth == 0 {
                return Some(chars[start..=offset].iter().collect());
            }
        }
    }
    None
}

fn strip_json_fences(value: &Value) -> Result<String, String> {
    let text = match value {
        Value::String(s) => s.clone(),
        _ => return Err("TypeError: text.trim is not a function".to_string()),
    };
    let trimmed = js_trim(&text).to_string();

    if let Some(rest) = trimmed.strip_prefix("```") {
        let body = strip_json_tag(rest);
        let closed = body
            .rfind("```")
            .filter(|close_at| body[close_at + 3..].trim_matches(js_whitespace).is_empty());
        if let Some(close_at) = closed {
            return Ok(js_trim(&body[..close_at]).to_string());
        }
    }

    let mut cursor = 0usize;
    while let Some(start_rel) = trimmed[cursor..].find("```") {
        let start = cursor + start_rel;
        let after_tag = strip_json_tag(&trimmed[start + 3..]);
        let rest_start = trimmed.len() - after_tag.len();
        if let Some(close_rel) = after_tag.find("```") {
            let content = js_trim(&trimmed[rest_start..rest_start + close_rel]);
            if serde_json::from_str::<Value>(content).is_ok() {
                return Ok(content.to_string());
            }
            cursor = rest_start + close_rel + 3;
        } else {
            break;
        }
    }

    if let Some(balanced) = extract_balanced_json(&trimmed) {
        return Ok(balanced);
    }
    if let (Some(first), Some(last)) = (trimmed.find('{'), trimmed.rfind('}')) {
        return Ok(if last > first {
            trimmed[first..last + 1].to_string()
        } else {
            trimmed
        });
    }
    Ok(trimmed)
}

fn select_envelope_candidate(parsed: Value) -> Value {
    let Value::Array(items) = parsed else {
        return parsed;
    };
    let candidates: Vec<Value> = items
        .iter()
        .filter(|entry| {
            matches!(entry, Value::Object(_)) && matches!(get(entry, "content"), Value::Array(_))
        })
        .cloned()
        .collect();
    if candidates.is_empty() {
        return Value::Array(items);
    }
    for candidate in &candidates {
        if let Value::Array(blocks) = get(candidate, "content") {
            let has_tool = blocks.iter().any(|block| {
                matches!(get(block, "type"), Value::String(s) if s == "tool_use" || s == "server_tool_use")
            });
            if has_tool {
                return candidate.clone();
            }
        }
    }
    candidates.last().cloned().unwrap_or(Value::Null)
}

fn normalize_envelope_block(block: &Value) -> Result<Value, String> {
    if js::is_undefined(block) || !matches!(block, Value::Object(_) | Value::Array(_)) {
        return Err("Error: Envelope content blocks must be objects.".to_string());
    }
    let kind = get(block, "type");
    let mut out: Map<String, Value> = Map::new();
    match &kind {
        Value::String(name) if name == "text" => {
            let Value::String(body) = get(block, "text") else {
                return Err("Error: Text blocks require a text string.".to_string());
            };
            out.insert("type".into(), Value::from("text"));
            out.insert(
                "text".into(),
                Value::String(repair_text_encoding(&Value::String(body))),
            );
            Ok(Value::Object(out))
        }
        Value::String(name) if name == "tool_use" || name == "server_tool_use" => {
            let trimmed = match get(block, "name") {
                Value::String(s) => js_trim(&s).to_string(),
                _ => String::new(),
            };
            if trimmed.is_empty() {
                return Err(format!("Error: {name} blocks require a name."));
            }
            let prefix = if name == "tool_use" {
                "toolu"
            } else {
                "srvtoolu"
            };
            let id = {
                let given = clean_text(&get(block, "id"));
                if given.is_empty() {
                    random_id(prefix)
                } else {
                    given
                }
            };
            let input = match get(block, "input") {
                value @ (Value::Object(_) | Value::Array(_)) if !js::is_undefined(&value) => value,
                _ => Value::Object(Map::new()),
            };
            out.insert("type".into(), Value::String(name.clone()));
            out.insert("id".into(), Value::String(id));
            out.insert("name".into(), Value::String(trimmed));
            out.insert("input".into(), input);
            Ok(Value::Object(out))
        }
        _ => Err(format!(
            "Error: Unsupported envelope block type '{}'.",
            js_string(&kind)
        )),
    }
}

fn parse_envelope_once(text: &Value) -> Result<Value, String> {
    let candidate = strip_json_fences(text)?;
    let parsed = match serde_json::from_str::<Value>(&candidate) {
        Ok(value) => value,
        Err(_) => {
            if candidate.contains("\\$") {
                let fixed = candidate.replace("\\$", "$");
                serde_json::from_str::<Value>(&fixed)
                    .map_err(|_| "SyntaxError: invalid JSON".to_string())?
            } else {
                return Err("SyntaxError: invalid JSON".to_string());
            }
        }
    };
    let parsed = select_envelope_candidate(parsed);
    let stop_reason = matches!(get(&parsed, "stop_reason"), Value::String(s) if s == "tool_use");
    let blocks: Vec<Value> = match get(&parsed, "content") {
        Value::Array(items) => items
            .iter()
            .map(normalize_envelope_block)
            .collect::<Result<Vec<_>, _>>()?,
        _ => Vec::new(),
    };
    if blocks.is_empty() {
        return Err("Error: Envelope content array is empty.".to_string());
    }
    let has_client = blocks
        .iter()
        .any(|block| matches!(get(block, "type"), Value::String(s) if s == "tool_use"));
    let has_server = blocks
        .iter()
        .any(|block| matches!(get(block, "type"), Value::String(s) if s == "server_tool_use"));
    if has_client && has_server {
        return Err("Error: Do not mix tool_use and server_tool_use in one response.".to_string());
    }
    let stop = if has_client || has_server || stop_reason {
        "tool_use"
    } else {
        "end_turn"
    };
    let mut out = Map::new();
    out.insert("stopReason".into(), Value::from(stop));
    out.insert("contentBlocks".into(), Value::Array(blocks));
    Ok(Value::Object(out))
}

/// Port of `parseStructuredEnvelope` (`src/session-core.js:2201`).
pub fn parse_structured_envelope(text: serde_json::Value) -> Result<serde_json::Value, String> {
    let mut envelope = parse_envelope_once(&text)?;
    for _ in 0..2 {
        let blocks = match get(&envelope, "contentBlocks") {
            Value::Array(items) => items,
            _ => break,
        };
        if blocks.len() != 1 {
            break;
        }
        let only = &blocks[0];
        if !matches!(get(only, "type"), Value::String(s) if s == "text") {
            break;
        }
        let Value::String(inner) = get(only, "text") else {
            break;
        };
        match parse_envelope_once(&Value::String(inner)) {
            Ok(next) => envelope = next,
            Err(_) => break,
        }
    }
    Ok(envelope)
}
