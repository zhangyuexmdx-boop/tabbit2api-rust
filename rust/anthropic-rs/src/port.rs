//! The Rust port of `src/anthropic.js`.
//!
//! `normalizeAnthropicRequest` is `normalizeAnthropicRequestCore` from `src/session-core.js`,
//! which pulls in the attachment code of `src/attachments.js`; `buildAnthropicResponse` builds the
//! Anthropic message shape from the pinned `crypto.randomUUID`. Values arrive as structured JSON
//! where JS `undefined`, non-UTF-8 strings and special numbers travel as one-key markers
//! (`{"$undefined": true}`, `{"$utf16": [...]}`, `{"$num": "NaN"}`), so every JS operation below
//! works on those markers rather than on `Option`.

#![forbid(unsafe_code)]

mod pinned;

use serde_json::{Map, Value};

use crate::js;

// ---- JS value helpers ------------------------------------------------------------------------

/// The single-key marker shape a structured value carries.
fn marker_key<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    v.as_object()
        .filter(|o| o.len() == 1)
        .and_then(|o| o.get(key))
}

/// JS `typeof` for a value that crossed the bridge.
fn js_typeof(v: &Value) -> &'static str {
    match v {
        Value::Null => "object",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "object",
        Value::Object(_) if js::is_undefined(v) => "undefined",
        Value::Object(_) if js::string_units(v).is_some() => "string",
        Value::Object(_)
            if marker_key(v, "$num").is_some() || marker_key(v, "$bigint").is_some() =>
        {
            "number"
        }
        Value::Object(_) => "object",
    }
}

/// JS truthiness: `undefined`, `null`, `0`, `NaN`, `""`, `false` are falsy; objects and arrays
/// are always truthy.
fn js_truthy(v: &Value) -> bool {
    if js::is_undefined(v) {
        return false;
    }
    if let Some(x) = js::as_number(v) {
        return x != 0.0 && !x.is_nan();
    }
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::String(s) => !s.is_empty(),
        Value::Array(_) => true,
        Value::Object(_) => !js_typeof(v).eq("undefined") && js_typeof(v) != "string",
        _ => true,
    }
}

/// Property access on any value: a primitive or `undefined` yields `undefined`, never a throw.
fn js_get(v: &Value, key: &str) -> Value {
    match v {
        Value::Object(o) => o.get(key).cloned().unwrap_or_else(js::undefined),
        _ => js::undefined(),
    }
}

/// `v[key]` where `v` is `null` or `undefined`: the `TypeError` the original throws.
fn read_prop(v: &Value, key: &str) -> Result<Value, String> {
    if js::is_undefined(v) {
        return Err(type_error(&format!(
            "Cannot read properties of undefined (reading '{key}')"
        )));
    }
    if v.is_null() {
        return Err(type_error(&format!(
            "Cannot read properties of null (reading '{key}')"
        )));
    }
    Ok(js_get(v, key))
}

/// `??`: the right-hand side only when the left is `undefined` or `null`.
fn nullish_or(v: &Value, fallback: Value) -> Value {
    if js::is_undefined(v) || v.is_null() {
        fallback
    } else {
        v.clone()
    }
}

/// The message text of a `TypeError`, prefixed so `index.cjs` rebuilds the real class.
fn type_error(message: &str) -> String {
    format!("TypeError: {message}")
}

/// Whether the value is a JS object (`typeof v === "object"`, arrays included, `null` included).
fn is_js_object(v: &Value) -> bool {
    js_typeof(v) == "object"
}

/// Whether the value is a JS object that is neither `null` nor an array.
fn is_plain_object(v: &Value) -> bool {
    is_js_object(v) && !v.is_null() && v.as_array().is_none()
}

/// The UTF-16 code units of a JS string value.
fn str_units(v: &Value) -> Option<Vec<u16>> {
    js::string_units(v)
}

/// JS `String(v)` as UTF-16 code units.
fn string_coerce(v: &Value) -> Vec<u16> {
    if let Some(units) = str_units(v) {
        return units;
    }
    match v {
        Value::String(s) => s.encode_utf16().collect(),
        Value::Number(n) => js::number_to_string(n.as_f64().unwrap_or(f64::NAN))
            .encode_utf16()
            .collect(),
        Value::Bool(b) => if *b { "true" } else { "false" }.encode_utf16().collect(),
        Value::Null => "null".encode_utf16().collect(),
        Value::Array(items) => {
            let mut out = Vec::new();
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.extend_from_slice(&",".encode_utf16().collect::<Vec<u16>>());
                }
                out.extend_from_slice(&string_coerce(item));
            }
            out
        }
        Value::Object(_) if marker_key(v, "$num").is_some() => marker_key(v, "$num")
            .and_then(|x| x.as_str())
            .map(|s| s.encode_utf16().collect())
            .unwrap_or_else(|| "[object Object]".encode_utf16().collect()),
        // An object with no `toString` of its own.
        _ => "[object Object]".encode_utf16().collect(),
    }
}

/// `String(v)` as a `String` (lossy for lone surrogates, which only matter for comparisons).
fn string_text(v: &Value) -> String {
    String::from_utf16_lossy(&string_coerce(v))
}

fn units_text(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

fn units_value(units: &[u16]) -> Value {
    js::utf16_string(units)
}

/// UTF-16 code units of a plain Rust string.
fn units_of(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

fn units_eq(a: &[u16], b: &str) -> bool {
    a == b.encode_utf16().collect::<Vec<u16>>().as_slice()
}

fn units_start_with(a: &[u16], b: &str) -> bool {
    let b = b.encode_utf16().collect::<Vec<u16>>();
    a.len() >= b.len() && a[..b.len()] == *b
}

fn units_lower(units: &[u16]) -> Vec<u16> {
    units
        .iter()
        .map(|&u| match char::from_u32(u as u32) {
            Some(c) => c
                .to_lowercase()
                .next()
                .map(|c| c as u32 as u16)
                .unwrap_or(u),
            None => u,
        })
        .collect()
}

fn unit_is_ws(u: u16) -> bool {
    char::from_u32(u as u32).is_some_and(|c| c.is_whitespace())
}

/// `String.prototype.trim`: strips leading and trailing White_Space code units.
fn trim_units(units: &[u16]) -> Vec<u16> {
    let mut start = 0;
    let mut end = units.len();
    while start < end && unit_is_ws(units[start]) {
        start += 1;
    }
    while end > start && unit_is_ws(units[end - 1]) {
        end -= 1;
    }
    units[start..end].to_vec()
}

/// `cleanText(value)`: a trimmed string, or `""` for anything that is not a string.
fn clean_text(v: &Value) -> Vec<u16> {
    match str_units(v) {
        Some(units) => trim_units(&units),
        None => Vec::new(),
    }
}

/// `cleanText(value)` compared with an empty string.
fn clean_text_empty(v: &Value) -> bool {
    clean_text(v).is_empty()
}

// ---- numbers ------------------------------------------------------------------------------

/// JS `Number(v)`.
fn js_number_value(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::Bool(b) => f64::from(*b),
        Value::Null => 0.0,
        Value::Array(items) => match items.len() {
            0 => 0.0,
            1 => js_number_value(&items[0]),
            _ => f64::NAN,
        },
        Value::String(s) => js_parse_number(s),
        Value::Object(_) if js::is_undefined(v) => f64::NAN,
        Value::Object(_) => {
            if let Some(text) = marker_key(v, "$num").and_then(|x| x.as_str()) {
                js_parse_number(text)
            } else {
                f64::NAN
            }
        }
    }
}

/// JS `Number(string)`: whitespace-trimmed decimal, hexadecimal, octal or binary, else `NaN`.
fn js_parse_number(text: &str) -> f64 {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return 0.0;
    }
    let (negative, body) = match trimmed.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => match trimmed.strip_prefix('+') {
            Some(rest) => (false, rest),
            None => (false, trimmed),
        },
    };
    let signed = |value: f64| -> f64 { if negative { -value } else { value } };
    if body == "Infinity" {
        return signed(f64::INFINITY);
    }
    for (prefix, radix) in [
        ("0x", 16u32),
        ("0X", 16),
        ("0b", 2),
        ("0B", 2),
        ("0o", 8),
        ("0O", 8),
    ] {
        if let Some(rest) = body.strip_prefix(prefix) {
            if let Ok(value) = i64::from_str_radix(rest, radix) {
                return signed(value as f64);
            }
            return f64::NAN;
        }
    }
    match body.parse::<f64>() {
        Ok(value) => signed(value),
        Err(_) => f64::NAN,
    }
}

// ---- `JSON.stringify` ---------------------------------------------------------------------

fn json_escape(units: &[u16]) -> String {
    let mut out = String::with_capacity(units.len());
    let mut i = 0;
    while i < units.len() {
        let u = units[i];
        // A well-formed surrogate pair serializes as one code point.
        if (0xD800..=0xDBFF).contains(&u)
            && i + 1 < units.len()
            && (0xDC00..=0xDFFF).contains(&units[i + 1])
        {
            let code =
                0x10000 + ((u32::from(u) - 0xD800) << 10) + (u32::from(units[i + 1]) - 0xDC00);
            out.push(char::from_u32(code).unwrap_or('\u{fffd}'));
            i += 2;
            continue;
        }
        if (0xD800..=0xDFFF).contains(&u) {
            out.push_str(&format!("\\u{:04x}", u));
            i += 1;
            continue;
        }
        match char::from_u32(u as u32) {
            Some('"') => out.push_str("\\\""),
            Some('\\') => out.push_str("\\\\"),
            Some('\u{08}') => out.push_str("\\b"),
            Some('\u{09}') => out.push_str("\\t"),
            Some('\u{0a}') => out.push_str("\\n"),
            Some('\u{0c}') => out.push_str("\\f"),
            Some('\u{0d}') => out.push_str("\\r"),
            Some(ch) if (ch as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", ch as u32)),
            Some(ch) => out.push(ch),
            None => i += 1,
        }
        i += 1;
    }
    out
}

fn js_number_json(n: f64) -> String {
    if n.is_nan() || n.is_infinite() {
        return "null".to_string();
    }
    if n == 0.0 && n.is_sign_negative() {
        return "0".to_string();
    }
    js::number_to_string(n)
}

/// JS `JSON.stringify(v)`: `None` for `undefined`, which an object property drops and an array
/// element turns into `null`.
fn js_stringify(v: &Value) -> Option<String> {
    stringify_value(v, false)
}

fn stringify_value(v: &Value, in_array: bool) -> Option<String> {
    if js::is_undefined(v) {
        return if in_array {
            Some("null".to_string())
        } else {
            None
        };
    }
    if let Some(units) = str_units(v) {
        let mut out = String::with_capacity(units.len() + 2);
        out.push('"');
        out.push_str(&json_escape(&units));
        out.push('"');
        return Some(out);
    }
    match v {
        Value::Null => Some("null".to_string()),
        Value::Bool(b) => Some(if *b { "true" } else { "false" }.to_string()),
        Value::Number(n) => Some(js_number_json(n.as_f64().unwrap_or(f64::NAN))),
        Value::Array(items) => {
            let mut out = String::from("[");
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                match stringify_value(item, true) {
                    Some(text) => out.push_str(&text),
                    None => out.push_str("null"),
                }
            }
            out.push(']');
            Some(out)
        }
        Value::Object(o) => {
            // Marker objects stand for the values they mark.
            if let Some(text) = marker_key(v, "$num").and_then(|x| x.as_str()) {
                return Some(js_number_json(js_parse_number(text)));
            }
            if let Some(units) = marker_key(v, "$date").and_then(|x| x.as_str()) {
                let mut out = String::with_capacity(units.len() + 2);
                out.push('"');
                out.push_str(units);
                out.push('"');
                return Some(out);
            }
            if let Some(source) = marker_key(v, "$regexp")
                .and_then(|r| r.get("source"))
                .and_then(|s| s.as_str())
            {
                let mut out = String::with_capacity(source.len() + 2);
                out.push('"');
                out.push_str(&json_escape(&source.encode_utf16().collect::<Vec<u16>>()));
                out.push('"');
                return Some(out);
            }
            if let Some(inner) = marker_key(v, "$object") {
                return stringify_value(inner, in_array);
            }
            if marker_key(v, "$map").is_some() || marker_key(v, "$set").is_some() {
                return Some("{}".to_string());
            }
            if marker_key(v, "$bytes").is_some() || marker_key(v, "$buffer").is_some() {
                let items: Vec<Value> = marker_key(v, "$bytes")
                    .or_else(|| marker_key(v, "$buffer"))
                    .and_then(|a| a.as_array())
                    .cloned()
                    .unwrap_or_default();
                let mut out = String::from("{");
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    out.push_str(&format!("\"{}\":{}", i, item));
                }
                out.push('}');
                return Some(out);
            }
            if marker_key(v, "$bigint").is_some() {
                return if in_array {
                    Some("null".to_string())
                } else {
                    None
                };
            }
            let mut out = String::from("{");
            let mut first = true;
            for (key, value) in o {
                if let Some(text) = stringify_value(value, false) {
                    if !first {
                        out.push(',');
                    }
                    first = false;
                    let mut k = String::with_capacity(key.len() + 2);
                    k.push('"');
                    k.push_str(&json_escape(&key.encode_utf16().collect::<Vec<u16>>()));
                    k.push('"');
                    out.push_str(&k);
                    out.push(':');
                    out.push_str(&text);
                }
            }
            out.push('}');
            Some(out)
        }
        _ => None,
    }
}

/// `clone(value)`: `value == null ? value : JSON.parse(JSON.stringify(value))`.
fn clone(v: &Value) -> Value {
    if js::is_undefined(v) || v.is_null() {
        return v.clone();
    }
    match js_stringify(v) {
        Some(text) => serde_json::from_str(&text).unwrap_or_else(|_| v.clone()),
        None => v.clone(),
    }
}

// ---- the pinned `crypto.randomUUID` ------------------------------------------------------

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

/// `randomId(prefix)`: `${prefix}_${crypto.randomUUID().replaceAll("-", "")}`.
fn random_id(prefix: &str) -> String {
    format!("{prefix}_{}", random_uuid())
}

// ---- base64 -------------------------------------------------------------------------------

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn b64_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    let mut i = 0;
    while i + 3 <= bytes.len() {
        let n = u32::from(bytes[i]) << 16 | u32::from(bytes[i + 1]) << 8 | u32::from(bytes[i + 2]);
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(B64[(n >> 6) as usize & 63] as char);
        out.push(B64[n as usize & 63] as char);
        i += 3;
    }
    let rest = &bytes[i..];
    match rest.len() {
        1 => {
            let n = u32::from(rest[0]) << 16;
            out.push(B64[(n >> 18) as usize & 63] as char);
            out.push(B64[(n >> 12) as usize & 63] as char);
            out.push('=');
            out.push('=');
        }
        2 => {
            let n = (u32::from(rest[0]) << 16) | (u32::from(rest[1]) << 8);
            out.push(B64[(n >> 18) as usize & 63] as char);
            out.push(B64[(n >> 12) as usize & 63] as char);
            out.push(B64[(n >> 6) as usize & 63] as char);
            out.push('=');
        }
        _ => {}
    }
    out
}

/// `Buffer.from(compact, "base64")`: every character outside the alphabet is ignored.
fn b64_decode(text: &str) -> Vec<u8> {
    let mut values = Vec::with_capacity(text.len());
    for &byte in text.as_bytes() {
        if let Some(index) = B64.iter().position(|&a| a == byte) {
            values.push(index as u8);
        }
    }
    let mut out = Vec::with_capacity(values.len() * 6 / 8 + 1);
    let mut acc = 0u32;
    let mut bits = 0u32;
    for &value in &values {
        acc = (acc << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
            acc &= (1u32 << bits) - 1;
        }
    }
    out
}

// ---- URLs -------------------------------------------------------------------------------

/// The slice of a URL that matters here: its protocol, its path and its serialized form.
struct ParsedUrl {
    protocol: String,
    path: String,
    serialized: String,
}

const SCHEME_TAIL: &[u8] = b"+-.0123456789";

fn scheme_of(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut i = 0;
    if bytes.first().copied().map(|b| b.is_ascii_alphabetic()) != Some(true) {
        return None;
    }
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_alphanumeric() || SCHEME_TAIL.contains(&b) {
            i += 1;
        } else {
            break;
        }
    }
    if i == 0 || i >= bytes.len() || bytes[i] != b':' {
        return None;
    }
    Some(text[..i].to_ascii_lowercase())
}

/// `new URL(text)`, reduced to what this port reads: the protocol, the path and `toString()`.
fn parse_url(text: &str) -> Option<ParsedUrl> {
    let scheme = scheme_of(text)?;
    let rest = &text[scheme.len() + 1..];
    let special = matches!(
        scheme.as_str(),
        "http" | "https" | "ws" | "wss" | "ftp" | "file"
    );
    if !special {
        // An opaque URL: the protocol is all that can be read from it.
        return Some(ParsedUrl {
            protocol: format!("{scheme}:"),
            path: String::new(),
            serialized: text.to_string(),
        });
    }
    // A special scheme ignores the slashes that follow it (`https:example.com` and
    // `https:///example.com` both parse to `https://example.com/`).
    let rest = rest.trim_start_matches(['/', '\\']);
    // Split the authority from the path at the first `/`, `?` or `#`.
    let split = rest
        .find(['/', '?', '#'])
        .map(|i| &rest[..i])
        .unwrap_or(rest);
    let tail = &rest[split.len()..];
    let authority = split.to_string();
    let mut port = String::new();
    let host_text = match authority.rsplit_once(':') {
        Some((host, port_part)) => {
            port = port_part.to_string();
            host.to_string()
        }
        None => authority.clone(),
    };
    let host = host_text.to_lowercase();
    let default = match scheme.as_str() {
        "http" | "ws" => Some("80"),
        "https" | "wss" => Some("443"),
        "ftp" => Some("21"),
        _ => None,
    };
    if default.is_some() && port == *default.unwrap_or_default() {
        port.clear();
    }
    let mut serialized = format!("{scheme}://{host}");
    if !port.is_empty() {
        serialized.push(':');
        serialized.push_str(&port);
    }
    if tail.is_empty() {
        serialized.push('/');
    } else {
        serialized.push_str(tail);
    }
    let path = if tail.is_empty() {
        "/".to_string()
    } else {
        match tail.find(['?', '#']) {
            Some(i) => tail[..i].to_string(),
            None => tail.to_string(),
        }
    };
    Some(ParsedUrl {
        protocol: format!("{scheme}:"),
        path,
        serialized,
    })
}

fn is_local_path(text: &str) -> bool {
    if text.len() >= 5 && text[..5].eq_ignore_ascii_case("file:") {
        return true;
    }
    let bytes = text.as_bytes();
    if bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && (bytes[2] == b'\\' || bytes[2] == b'/')
    {
        return true;
    }
    if bytes.len() >= 2 && bytes[0] == b'\\' && bytes[1] == b'\\' {
        return true;
    }
    // `^\/(?!\/)`: a leading slash that is not followed by another slash.
    bytes.first() == Some(&b'/') && bytes.get(1) != Some(&b'/')
}

/// `decodeURIComponent(name)`: percent-decoded, UTF-8 decoded.
fn decode_uri_component(text: &str) -> Result<Vec<u8>, String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'%' {
            out.push(bytes[i]);
            i += 1;
            continue;
        }
        if i + 2 >= bytes.len() {
            return Err("URIError: URI malformed".to_string());
        }
        let hi = (bytes[i + 1] as char).to_digit(16);
        let lo = (bytes[i + 2] as char).to_digit(16);
        match (hi, lo) {
            (Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 3;
            }
            _ => return Err("URIError: URI malformed".to_string()),
        }
    }
    Ok(out)
}

// ---- attachments.js ---------------------------------------------------------------------

const IMAGE_EXTENSIONS: [&str; 5] = ["png", "jpg", "jpeg", "webp", "gif"];
const ALLOWED_EXTENSIONS: [&str; 23] = [
    "png", "jpg", "jpeg", "webp", "gif", "txt", "md", "json", "js", "ts", "tsx", "jsx", "css",
    "html", "xml", "csv", "pdf", "docx", "ppt", "pptx", "xls", "xlsx", "epub",
];
const MAX_ATTACHMENTS: i64 = 5;
const MAX_ATTACHMENT_BYTES: i64 = 20 * 1024 * 1024;
const MAX_TOTAL_ATTACHMENT_BYTES: i64 = 100 * 1024 * 1024;
const MAX_GIF_BYTES: i64 = 2 * 1024 * 1024;

fn attachment_error(message: &str) -> String {
    message.to_string()
}

/// `normalizeMimeType(value)`.
fn normalize_mime_type(v: &Value) -> Vec<u16> {
    let text = clean_text(v);
    if text.is_empty() {
        return Vec::new();
    }
    let lowered = units_lower(&text);
    let head = match units_text(&lowered).split_once(';') {
        Some((head, _)) => head.encode_utf16().collect::<Vec<u16>>(),
        None => lowered,
    };
    trim_units(&head)
}

/// `extensionFromMimeType(mimeType)`: the last mapping of the inverted map, as the source builds it.
fn extension_from_mime_type(mime_type: &Value) -> String {
    let normalized = units_text(&normalize_mime_type(mime_type));
    match normalized.as_str() {
        "image/png" => "png",
        "image/jpeg" | "image/jpg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "text/plain" => "txt",
        "text/markdown" => "md",
        "application/json" | "text/json" => "json",
        "text/javascript" | "application/javascript" | "application/x-javascript" => "js",
        "text/typescript" | "application/typescript" => "ts",
        "text/css" => "css",
        "text/html" | "application/xhtml+xml" => "html",
        "application/xml" | "text/xml" => "xml",
        "text/csv" => "csv",
        "application/pdf" => "pdf",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => "docx",
        "application/vnd.ms-powerpoint" => "ppt",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => "pptx",
        "application/vnd.ms-excel" => "xls",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => "xlsx",
        "application/epub+zip" => "epub",
        _ => "",
    }
    .to_string()
}

/// `mimeTypeFromExtension(extension)`.
fn mime_type_from_extension(extension: &str) -> String {
    match extension.to_lowercase().as_str() {
        "png" => "image/png",
        "jpg" => "image/jpg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "txt" => "text/plain",
        "md" => "text/markdown",
        "json" => "text/json",
        "js" => "application/x-javascript",
        "ts" => "application/typescript",
        "tsx" | "jsx" => "",
        "css" => "text/css",
        "html" => "application/xhtml+xml",
        "xml" => "text/xml",
        "csv" => "text/csv",
        "pdf" => "application/pdf",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "ppt" => "application/vnd.ms-powerpoint",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "xls" => "application/vnd.ms-excel",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "epub" => "application/epub+zip",
        _ => "",
    }
    .to_string()
}

/// `extensionFromFilename(filename)`: `/\.([^.\\/]+)$/`.
fn extension_from_filename(filename: &Value) -> String {
    let text = units_text(&clean_text(filename));
    let bytes: Vec<char> = text.chars().collect();
    let dot = bytes.iter().rposition(|&c| c == '.');
    match dot {
        Some(index) if index + 1 < bytes.len() => {
            let tail: String = bytes[index + 1..].iter().collect();
            if tail.chars().all(|c| c != '.' && c != '/' && c != '\\') {
                return tail.to_lowercase();
            }
            String::new()
        }
        _ => String::new(),
    }
}

/// `safeFilename(value, fallback)`.
fn safe_filename(value: &Value, fallback: &str) -> String {
    let text = units_text(&clean_text(value));
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if matches!(
            chars[i],
            '/' | '\\' | ':' | '"' | '*' | '?' | '<' | '>' | '|'
        ) {
            while i < chars.len()
                && matches!(
                    chars[i],
                    '/' | '\\' | ':' | '"' | '*' | '?' | '<' | '>' | '|'
                )
            {
                i += 1;
            }
            out.push('_');
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    if out.is_empty() {
        fallback.to_string()
    } else {
        out
    }
}

/// `ensureFilenameExtension(filename, extension)`.
fn ensure_filename_extension(filename: &Value, extension: &str) -> String {
    let name = units_text(&clean_text(filename));
    if name.is_empty() {
        return format!("attachment.{extension}");
    }
    if !extension_from_filename(&units_value(&units_of(&name))).is_empty() {
        name
    } else {
        format!("{name}.{extension}")
    }
}

/// `ensureAllowedExtension(extension, filename)`.
fn ensure_allowed_extension(extension: &str, filename: &str) -> Result<(), String> {
    if extension.is_empty() || !ALLOWED_EXTENSIONS.contains(&extension) {
        let shown = if extension.is_empty() {
            "unknown"
        } else {
            extension
        };
        let who = if filename.is_empty() {
            "attachment"
        } else {
            filename
        };
        return Err(attachment_error(&format!(
            "Unsupported attachment type '{shown}' for '{who}'."
        )));
    }
    Ok(())
}

/// `ensureCompatibleKind(preferredKind, extension, filename)`.
fn ensure_compatible_kind(
    preferred_kind: &str,
    extension: &str,
    filename: &str,
) -> Result<(), String> {
    if preferred_kind != "image" {
        return Ok(());
    }
    if !IMAGE_EXTENSIONS.contains(&extension) {
        let who = if filename.is_empty() {
            "attachment"
        } else {
            filename
        };
        return Err(attachment_error(&format!(
            "Image attachment '{who}' must use png, jpg, jpeg, webp, or gif."
        )));
    }
    Ok(())
}

/// `attachmentKind(preferredKind, extension, mimeType)`.
fn attachment_kind(preferred_kind: &str, extension: &str, mime_type: &Value) -> String {
    if preferred_kind == "image" {
        return "image".to_string();
    }
    if IMAGE_EXTENSIONS.contains(&extension)
        || units_start_with(&normalize_mime_type(mime_type), "image/")
    {
        return "image".to_string();
    }
    "document".to_string()
}

/// `validateAttachmentSize(attachment)`.
fn validate_attachment_size(filename: &str, size_bytes: i64) -> Result<(), String> {
    if size_bytes > MAX_ATTACHMENT_BYTES {
        return Err(attachment_error(&format!(
            "Attachment '{filename}' exceeds the 20 MiB per-file limit."
        )));
    }
    let name = units_value(&units_of(filename));
    if extension_from_filename(&name) == "gif" && size_bytes > MAX_GIF_BYTES {
        return Err(attachment_error(&format!(
            "GIF attachment '{filename}' exceeds the 2 MiB GIF limit."
        )));
    }
    Ok(())
}

/// `basenameFromUrl(value)`: the last non-empty path segment, percent-decoded and trimmed.
fn basename_from_url(url: &str) -> Vec<u16> {
    let name = match parse_url(url) {
        Some(parsed) => parsed
            .path
            .split('/')
            .rfind(|part| !part.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_default(),
        None => String::new(),
    };
    match decode_uri_component(&name) {
        Ok(bytes) => match String::from_utf8(bytes) {
            Ok(text) => trim_units(&units_of(&text)),
            Err(_) => Vec::new(),
        },
        Err(_) => Vec::new(),
    }
}

/// `rejectFileId(value)`.
fn reject_file_id(value: &Value) -> Result<(), String> {
    if is_js_object(value) && !value.is_null() && !clean_text_empty(&js_get(value, "file_id")) {
        return Err(attachment_error(
            "OpenAI file_id attachments are not supported by this local gateway; send file_data or file_url instead.",
        ));
    }
    Ok(())
}

/// `parseDataUrl(value)`.
fn parse_data_url(value: &Value) -> Result<(Vec<u16>, String, i64), String> {
    let text = units_text(&clean_text(value));
    let comma = text.find(',');
    let (meta, data) = match comma {
        Some(index) if text.starts_with("data:") => (&text[5..index], &text[index + 1..]),
        _ => return Err(attachment_error("Attachment data URL is malformed.")),
    };
    let parts: Vec<&str> = meta.split(';').filter(|p| !p.is_empty()).collect();
    let is_base64 = parts.iter().any(|part| part.to_lowercase() == "base64");
    let mime_candidate = parts
        .iter()
        .find(|part| part.contains('/'))
        .copied()
        .unwrap_or("");
    let mime_type = normalize_mime_type(&Value::String(mime_candidate.to_string()));
    let bytes = if is_base64 {
        let compact: String = data.chars().filter(|c| !c.is_whitespace()).collect();
        let base64_char = |c: char| c.is_ascii_alphanumeric() || c == '+' || c == '/';
        let valid = {
            let body = compact.trim_end_matches('=');
            compact.len() - body.len() <= 2 && body.chars().all(base64_char)
        };
        if compact.is_empty() || compact.len() % 4 == 1 || !valid {
            return Err(attachment_error("Attachment data URL has no content."));
        }
        b64_decode(&compact)
    } else {
        match decode_uri_component(data) {
            Ok(decoded) => decoded,
            Err(e) => return Err(format!("TypeError: {e}")),
        }
    };
    if bytes.is_empty() {
        return Err(attachment_error("Attachment data URL has no content."));
    }
    Ok((mime_type, b64_encode(&bytes), bytes.len() as i64))
}

/// `normalizeSourceUrl(value)`.
fn normalize_source_url(value: &Value) -> Result<String, String> {
    let text = units_text(&clean_text(value));
    if text.is_empty() {
        return Err(attachment_error("Attachment URL is empty."));
    }
    if is_local_path(&text) {
        return Err(attachment_error(
            "Local file paths are not supported for attachments; use data:, http:, or https: URLs.",
        ));
    }
    let parsed = match parse_url(&text) {
        Some(parsed) => parsed,
        None => {
            return Err(attachment_error(
                "Attachment source must be a data:, http:, or https: URL.",
            ));
        }
    };
    if parsed.protocol != "http:" && parsed.protocol != "https:" {
        return Err(attachment_error(
            "Attachment source must be a data:, http:, or https: URL.",
        ));
    }
    Ok(parsed.serialized)
}

/// `normalizeAttachmentCandidate(candidate)`; the Anthropic path builds candidates directly,
/// so `stringCandidate` is not needed here.
fn normalize_attachment_candidate(candidate: &Value) -> Result<Option<Value>, String> {
    if !is_js_object(candidate) || candidate.is_null() || candidate.as_array().is_some() {
        return Ok(None);
    }
    reject_file_id(candidate)?;

    let preferred_kind = if units_eq(&string_coerce(&js_get(candidate, "kind")), "image") {
        "image"
    } else {
        "document"
    };
    let mut filename_hint = {
        let a = &js_get(candidate, "filename");
        let b = &js_get(candidate, "name");
        let c = &js_get(candidate, "title");
        let chosen = if js_truthy(a) {
            a.clone()
        } else if js_truthy(b) {
            b.clone()
        } else if js_truthy(c) {
            c.clone()
        } else {
            js::undefined()
        };
        units_text(&clean_text(&chosen))
    };
    let mut mime_type = {
        let a = &js_get(candidate, "mimeType");
        let b = &js_get(candidate, "media_type");
        let chosen = if js_truthy(a) { a.clone() } else { b.clone() };
        normalize_mime_type(&chosen)
    };
    let mut extension;

    let source = units_text(&string_coerce(&js_get(candidate, "source")));
    if source == "data" {
        let parsed = parse_data_url(&js_get(candidate, "data"))?;
        let combined = {
            let a = &units_value(&mime_type.clone());
            let b = &units_value(&parsed.0.clone());
            if js_truthy(a) { a.clone() } else { b.clone() }
        };
        mime_type = normalize_mime_type(&combined);
        let from_name = extension_from_filename(&units_value(&units_of(&filename_hint)));
        extension = if !from_name.is_empty() {
            from_name
        } else {
            extension_from_mime_type(&units_value(&mime_type.clone()))
        };
        ensure_allowed_extension(&extension, &filename_hint)?;
        ensure_compatible_kind(preferred_kind, &extension, &filename_hint)?;
        let base = if preferred_kind == "image" {
            "image"
        } else {
            "attachment"
        };
        filename_hint = safe_filename(&units_value(&units_of(&filename_hint)), base);
        extension = {
            let from_name = extension_from_filename(&units_value(&units_of(&filename_hint)));
            if !from_name.is_empty() {
                from_name
            } else {
                extension_from_mime_type(&units_value(&mime_type.clone()))
            }
        };
        let filename =
            ensure_filename_extension(&units_value(&units_of(&filename_hint)), &extension);
        let mut attachment = Map::new();
        attachment.insert(
            "kind".into(),
            Value::from(attachment_kind(
                preferred_kind,
                &extension,
                &units_value(&mime_type.clone()),
            )),
        );
        attachment.insert("filename".into(), units_value(&units_of(&filename)));
        let mime_out = if !mime_type.is_empty() {
            units_value(&mime_type.clone())
        } else {
            units_value(&units_of(&mime_type_from_extension(&extension)))
        };
        attachment.insert("mimeType".into(), mime_out);
        attachment.insert("source".into(), Value::from("data"));
        attachment.insert("bytes".into(), Value::from(parsed.1));
        attachment.insert("sizeBytes".into(), Value::from(parsed.2));
        validate_attachment_size(&filename, parsed.2)?;
        return Ok(Some(Value::Object(attachment)));
    }

    if source == "url" {
        let url = normalize_source_url(&js_get(candidate, "url"))?;
        let url_filename = basename_from_url(&url);
        filename_hint = safe_filename(
            &units_value(&units_of(&filename_hint)),
            &units_text(&url_filename),
        );
        let from_name = extension_from_filename(&units_value(&units_of(&filename_hint)));
        let from_url = extension_from_filename(&units_value(&url_filename.clone()));
        extension = if !from_name.is_empty() {
            from_name
        } else if !from_url.is_empty() {
            from_url
        } else {
            extension_from_mime_type(&units_value(&mime_type.clone()))
        };
        ensure_allowed_extension(&extension, &filename_hint)?;
        ensure_compatible_kind(preferred_kind, &extension, &filename_hint)?;
        let filename =
            ensure_filename_extension(&units_value(&units_of(&filename_hint)), &extension);
        let mut attachment = Map::new();
        attachment.insert(
            "kind".into(),
            Value::from(attachment_kind(
                preferred_kind,
                &extension,
                &units_value(&mime_type.clone()),
            )),
        );
        attachment.insert("filename".into(), units_value(&units_of(&filename)));
        let mime_out = if !mime_type.is_empty() {
            units_value(&mime_type.clone())
        } else {
            units_value(&units_of(&mime_type_from_extension(&extension)))
        };
        attachment.insert("mimeType".into(), mime_out);
        attachment.insert("source".into(), Value::from("url"));
        attachment.insert("url".into(), Value::from(url.clone()));
        attachment.insert("sourceUrl".into(), Value::from(url));
        return Ok(Some(Value::Object(attachment)));
    }

    Ok(None)
}

/// `isAnthropicAttachmentBlock(block)`.
fn is_anthropic_attachment_block(block: &Value) -> bool {
    is_plain_object(block)
        && (units_eq(&string_coerce(&js_get(block, "type")), "image")
            || units_eq(&string_coerce(&js_get(block, "type")), "document"))
}

/// `normalizeAnthropicAttachmentBlock(block)`.
fn normalize_anthropic_attachment_block(block: &Value) -> Result<Option<Value>, String> {
    if !is_plain_object(block) {
        return Ok(None);
    }
    let block_type = js_get(block, "type");
    let type_text = string_coerce(&block_type);
    if !units_eq(&type_text, "image") && !units_eq(&type_text, "document") {
        return Ok(None);
    }
    let type_name = units_text(&type_text);
    let source = js_get(block, "source");
    if !is_js_object(&source) || source.is_null() {
        return Err(attachment_error(&format!(
            "{type_name} attachment requires a source object."
        )));
    }
    reject_file_id(&source)?;

    let source_type = units_text(&string_coerce(&js_get(&source, "type")));
    let filename = {
        let a = &js_get(block, "filename");
        let b = &js_get(block, "name");
        let c = &js_get(block, "title");
        if js_truthy(a) {
            a.clone()
        } else if js_truthy(b) {
            b.clone()
        } else if js_truthy(c) {
            c.clone()
        } else {
            js::undefined()
        }
    };
    let mime = {
        let a = &js_get(&source, "media_type");
        let b = &js_get(block, "media_type");
        let c = &js_get(block, "mimeType");
        if js_truthy(a) {
            a.clone()
        } else if js_truthy(b) {
            b.clone()
        } else {
            c.clone()
        }
    };
    let kind = if type_name == "image" {
        "image"
    } else {
        "document"
    };

    if source_type == "base64" {
        let media = {
            let a = &js_get(&source, "media_type");
            let b = &js_get(block, "media_type");
            if js_truthy(a) {
                a.clone()
            } else if js_truthy(b) {
                b.clone()
            } else {
                units_value(&units_of("application/octet-stream"))
            }
        };
        let data = js_get(&source, "data");
        let data_text = if js_truthy(&data) {
            string_text(&data)
        } else {
            String::new()
        };
        let mut candidate = Map::new();
        candidate.insert("kind".into(), Value::from(kind));
        candidate.insert("filename".into(), filename);
        candidate.insert("mimeType".into(), mime);
        candidate.insert("source".into(), Value::from("data"));
        candidate.insert(
            "data".into(),
            Value::from(format!("data:{};base64,{}", string_text(&media), data_text)),
        );
        return normalize_attachment_candidate(&Value::Object(candidate));
    }

    if source_type == "url" {
        let mut candidate = Map::new();
        candidate.insert("kind".into(), Value::from(kind));
        candidate.insert("filename".into(), filename);
        candidate.insert("mimeType".into(), mime);
        candidate.insert("source".into(), Value::from("url"));
        candidate.insert("url".into(), js_get(&source, "url"));
        return normalize_attachment_candidate(&Value::Object(candidate));
    }

    Err(attachment_error(&format!(
        "{type_name} attachment source must be base64 or URL."
    )))
}

/// `collect(value, normalizer)`.
fn collect(value: &Value) -> Result<Vec<Value>, String> {
    if !js_truthy(value) {
        return Ok(Vec::new());
    }
    if let Value::Array(items) = value {
        let mut out = Vec::new();
        for entry in items {
            out.extend(collect(entry)?);
        }
        return Ok(out);
    }
    if !is_js_object(value) {
        return Ok(Vec::new());
    }
    if let Some(attachment) = normalize_anthropic_attachment_block(value)? {
        return Ok(vec![attachment]);
    }
    let mut out = Vec::new();
    let content = js_get(value, "content");
    if content.as_array().is_some() {
        out.extend(collect(&content)?);
    }
    let messages = js_get(value, "messages");
    if messages.as_array().is_some() {
        out.extend(collect(&messages)?);
    }
    Ok(out)
}

/// `validateAttachmentSet(attachments)`.
fn validate_attachment_set(attachments: &[Value]) -> Result<Vec<Value>, String> {
    if attachments.len() as i64 > MAX_ATTACHMENTS {
        return Err(attachment_error(&format!(
            "Too many attachments: maximum {MAX_ATTACHMENTS} files are supported."
        )));
    }
    let mut total = 0i64;
    for attachment in attachments.iter() {
        let filename = js_get(attachment, "filename");
        let size = js_get(attachment, "sizeBytes");
        if let Some(bytes) = size.as_i64() {
            validate_attachment_size(&string_text(&filename), bytes)?;
            total += bytes;
        }
    }
    if total > MAX_TOTAL_ATTACHMENT_BYTES {
        return Err(attachment_error(
            "Attachments exceed the 100 MiB total size limit.",
        ));
    }
    Ok(attachments.to_owned())
}

/// `collectAnthropicAttachments(messages)`.
fn collect_anthropic_attachments(messages: &Value) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    if let Value::Array(items) = messages {
        for message in items {
            out.extend(collect(&js_get(message, "content"))?);
        }
    }
    validate_attachment_set(&out)
}

// ---- session-core.js ---------------------------------------------------------------------

/// `normalizeSystem(system)`.
fn normalize_system(system: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    let push = |out: &mut Vec<Value>, units: Vec<u16>| {
        if !units.is_empty() {
            out.push(units_value(&units));
        }
    };
    if let Some(units) = str_units(system) {
        push(&mut out, trim_units(&units));
        return out;
    }
    if let Value::Array(items) = system {
        for entry in items {
            if let Some(units) = str_units(entry) {
                push(&mut out, trim_units(&units));
            } else if is_js_object(entry) && !entry.is_null() {
                let text = js_get(entry, "text");
                if let Some(units) = str_units(&text) {
                    push(&mut out, trim_units(&units));
                }
            }
        }
    }
    out
}

/// `normalizeMixedToolResultContent(content)`.
fn normalize_mixed_tool_result_content(content: &Value) -> Vec<Value> {
    if str_units(content).is_some() {
        let mut block = Map::new();
        block.insert("type".into(), Value::from("text"));
        block.insert("text".into(), content.clone());
        return vec![Value::Object(block)];
    }
    if let Value::Array(items) = content {
        let mut out = Vec::new();
        for entry in items {
            out.extend(normalize_mixed_tool_result_content(entry));
        }
        return out;
    }
    if !is_js_object(content) || content.is_null() {
        return Vec::new();
    }
    let type_value = js_get(content, "type");
    let text = js_get(content, "text");
    if units_eq(&string_coerce(&type_value), "text") && str_units(&text).is_some() {
        return vec![content.clone()];
    }
    let mut block = Map::new();
    block.insert("type".into(), Value::from("json"));
    block.insert("value".into(), clone(content));
    vec![Value::Object(block)]
}

/// `normalizeAnthropicBlock(block)`.
fn normalize_anthropic_block(block: &Value) -> Result<Vec<Value>, String> {
    if !js_truthy(block) || !is_js_object(block) {
        return Ok(Vec::new());
    }
    let block_type = js_get(block, "type");
    let type_units = string_coerce(&block_type);
    if units_eq(&type_units, "text") {
        let text = js_get(block, "text");
        if str_units(&text).is_some() {
            let mut out = Map::new();
            out.insert("type".into(), Value::from("text"));
            out.insert("text".into(), text);
            return Ok(vec![Value::Object(out)]);
        }
    }
    if units_eq(&type_units, "tool_use") {
        let id = clean_text(&js_get(block, "id"));
        let id = if id.is_empty() {
            units_value(&units_of(&random_id("toolu")))
        } else {
            units_value(&id)
        };
        let name = units_value(&clean_text(&js_get(block, "name")));
        let input = js_get(block, "input");
        let input = if js_truthy(&input) && is_js_object(&input) {
            clone(&input)
        } else {
            Value::Object(Map::new())
        };
        let mut out = Map::new();
        out.insert("type".into(), Value::from("tool_use"));
        out.insert("id".into(), id);
        out.insert("name".into(), name);
        out.insert("input".into(), input);
        return Ok(vec![Value::Object(out)]);
    }
    if units_eq(&type_units, "tool_result") {
        let tool_use_id = clean_text(&js_get(block, "tool_use_id"));
        let mut out = Map::new();
        out.insert("type".into(), Value::from("tool_result"));
        out.insert("tool_use_id".into(), units_value(&tool_use_id));
        out.insert(
            "is_error".into(),
            Value::Bool(js_truthy(&js_get(block, "is_error"))),
        );
        out.insert(
            "content".into(),
            Value::Array(normalize_mixed_tool_result_content(&js_get(
                block, "content",
            ))),
        );
        return Ok(vec![Value::Object(out)]);
    }
    if units_eq(&type_units, "thinking") {
        let text = js_get(block, "text");
        if str_units(&text).is_some() {
            let mut out = Map::new();
            out.insert("type".into(), Value::from("text"));
            out.insert("text".into(), text);
            return Ok(vec![Value::Object(out)]);
        }
    }
    if is_anthropic_attachment_block(block) {
        return Ok(Vec::new());
    }
    let mut out = Map::new();
    out.insert("type".into(), Value::from("text"));
    out.insert(
        "text".into(),
        units_value(&units_of(
            &js_stringify(block).unwrap_or_else(|| "undefined".to_string()),
        )),
    );
    Ok(vec![Value::Object(out)])
}

/// `normalizeMessageArray(messages, normalizeAnthropicBlock)`.
fn normalize_message_array(messages: &Value) -> Result<Vec<Value>, String> {
    let Value::Array(items) = messages else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for message in items {
        let role = {
            let trimmed = clean_text(&js_get(message, "role"));
            if trimmed.is_empty() {
                units_value(&units_of("user"))
            } else {
                units_value(&trimmed)
            }
        };
        let content_value = js_get(message, "content");
        let mut content: Vec<Value> = Vec::new();
        if str_units(&content_value).is_some() {
            let mut block = Map::new();
            block.insert("type".into(), Value::from("text"));
            block.insert("text".into(), content_value.clone());
            content.push(Value::Object(block));
        } else if let Value::Array(entries) = &content_value {
            for entry in entries {
                content.extend(normalize_anthropic_block(entry)?);
            }
        } else if js_truthy(&content_value) && is_js_object(&content_value) {
            content.extend(normalize_anthropic_block(&content_value)?);
        }
        content.retain(js_truthy);
        let kept = !content.is_empty();
        let mut record = Map::new();
        record.insert("role".into(), role);
        record.insert("content".into(), Value::Array(content));
        if kept {
            out.push(Value::Object(record));
        }
    }
    Ok(out)
}

/// `ensureMessageForAttachments(messages, attachments)`.
fn ensure_message_for_attachments(messages: Vec<Value>, attachments: &[Value]) -> Vec<Value> {
    if !messages.is_empty() || attachments.is_empty() {
        return messages;
    }
    let mut block = Map::new();
    block.insert("type".into(), Value::from("text"));
    block.insert(
        "text".into(),
        Value::from("Please analyze the attached file(s)."),
    );
    let mut message = Map::new();
    message.insert("role".into(), Value::from("user"));
    message.insert("content".into(), Value::Array(vec![Value::Object(block)]));
    vec![Value::Object(message)]
}

// ---- anthropic.js ------------------------------------------------------------------------

/// Spreads `block.extra` into the object being built.
fn spread_extra(out: &mut Map<String, Value>, extra: &Value) {
    if let Some(units) = str_units(extra) {
        for (i, unit) in units.iter().enumerate() {
            out.insert(i.to_string(), units_value(&[*unit]));
        }
        return;
    }
    match extra {
        Value::Object(o) => {
            for (key, value) in o {
                out.insert(key.clone(), value.clone());
            }
        }
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                out.insert(i.to_string(), item.clone());
            }
        }
        _ => {}
    }
}

/// `blockToAnthropic(block)`.
fn block_to_anthropic(block: &Value) -> Result<Value, String> {
    let block_type = read_prop(block, "type")?;
    let type_units = string_coerce(&block_type);
    if units_eq(&type_units, "text") {
        let mut out = Map::new();
        out.insert("type".into(), Value::from("text"));
        out.insert("text".into(), js_get(block, "text"));
        return Ok(Value::Object(out));
    }
    if units_eq(&type_units, "tool_use") || units_eq(&type_units, "server_tool_use") {
        let mut out = Map::new();
        out.insert("type".into(), block_type);
        out.insert("id".into(), js_get(block, "id"));
        out.insert("name".into(), js_get(block, "name"));
        out.insert("input".into(), js_get(block, "input"));
        return Ok(Value::Object(out));
    }
    if units_eq(&type_units, "server_tool_result") {
        let mut out = Map::new();
        out.insert("type".into(), js_get(block, "result_type"));
        out.insert("tool_use_id".into(), js_get(block, "tool_use_id"));
        out.insert(
            "is_error".into(),
            Value::Bool(js_truthy(&js_get(block, "is_error"))),
        );
        out.insert("content".into(), js_get(block, "content"));
        spread_extra(&mut out, &js_get(block, "extra"));
        return Ok(Value::Object(out));
    }
    let mut out = Map::new();
    out.insert("type".into(), Value::from("text"));
    out.insert(
        "text".into(),
        units_value(&units_of(
            &js_stringify(block).unwrap_or_else(|| "undefined".to_string()),
        )),
    );
    Ok(Value::Object(out))
}

/// `responseUsage(usageEstimate)`.
fn response_usage(session_result: &Value) -> Result<Value, String> {
    let estimate = js_get(session_result, "usageEstimate");
    let input_tokens = read_prop(&estimate, "input_tokens")?;
    let output_tokens = read_prop(&estimate, "output_tokens")?;
    let server_tool_use = read_prop(&estimate, "server_tool_use")?;
    let web_search = read_prop(&server_tool_use, "web_search_requests")?;
    let web_fetch = read_prop(&server_tool_use, "web_fetch_requests")?;
    let mut server = Map::new();
    server.insert("web_search_requests".into(), web_search);
    server.insert("web_fetch_requests".into(), web_fetch);
    let mut usage = Map::new();
    usage.insert("input_tokens".into(), input_tokens);
    usage.insert("output_tokens".into(), output_tokens);
    usage.insert("cache_creation_input_tokens".into(), Value::Null);
    usage.insert("cache_read_input_tokens".into(), Value::Null);
    usage.insert("server_tool_use".into(), Value::Object(server));
    Ok(Value::Object(usage))
}

// ---- the two exports --------------------------------------------------------------------

/// Port of `normalizeAnthropicRequest` (`src/anthropic.js:71`).
pub fn normalize_anthropic_request(
    body: serde_json::Value,
    helpers: serde_json::Value,
) -> Result<serde_json::Value, String> {
    // `helpers = {}` is the default parameter, so `undefined` becomes `{}`; `null` throws on the
    // property read. A function never crosses the bridge, so the model is `body?.model`.
    if helpers.is_null() {
        return Err(type_error(
            "Cannot read properties of null (reading 'normalizeModel')",
        ));
    }

    let model = js_get(&body, "model");

    let mut client_tools: Vec<Value> = Vec::new();
    let server_tools: Vec<Value> = Vec::new();
    let mut invalid_tool_types: Vec<Value> = Vec::new();
    let tools = js_get(&body, "tools");
    if let Value::Array(items) = &tools {
        for tool in items {
            let tool_type = js_get(tool, "type");
            if js_typeof(&tool_type) == "string" {
                let trimmed = trim_units(&string_coerce(&tool_type));
                if !trimmed.is_empty() {
                    invalid_tool_types.push(units_value(&trimmed));
                    continue;
                }
            }
            if js_truthy(tool) && is_js_object(tool) {
                let name = js_get(tool, "name");
                if js_typeof(&name) == "string" {
                    let description = js_get(tool, "description");
                    let description = if js_typeof(&description) == "string" {
                        units_value(&trim_units(&string_coerce(&description)))
                    } else {
                        Value::String(String::new())
                    };
                    let input_schema = js_get(tool, "input_schema");
                    let input_schema = if js_truthy(&input_schema) && is_js_object(&input_schema) {
                        clone(&input_schema)
                    } else {
                        Value::Object(Map::new())
                    };
                    let mut entry = Map::new();
                    entry.insert("kind".into(), Value::from("client"));
                    entry.insert(
                        "name".into(),
                        units_value(&trim_units(&string_coerce(&name))),
                    );
                    entry.insert("description".into(), description);
                    entry.insert("inputSchema".into(), input_schema);
                    client_tools.push(Value::Object(entry));
                }
            }
        }
    }

    let attachments = collect_anthropic_attachments(&js_get(&body, "messages"))?;
    let messages_raw = normalize_message_array(&js_get(&body, "messages"))?;
    let messages = ensure_message_for_attachments(messages_raw, &attachments);

    let public_model = {
        let value = js_get(&body, "model");
        if js_truthy(&value) {
            value
        } else {
            Value::Null
        }
    };
    let metadata = {
        let value = js_get(&body, "metadata");
        if js_truthy(&value) && is_js_object(&value) {
            clone(&value)
        } else {
            Value::Object(Map::new())
        }
    };
    let stream = Value::Bool(js_truthy(&js_get(&body, "stream")));
    let max_tokens_raw = js_get(&body, "max_tokens");
    let max_tokens = js_number_value(&max_tokens_raw);
    let max_output_tokens = if max_tokens.is_finite() && max_tokens > 0.0 {
        js::number(max_tokens)
    } else {
        Value::Null
    };
    let thinking_raw = js_get(&body, "thinking");
    let effort = js_get(&body, "reasoning_effort");
    let thinking = if !(js::is_undefined(&thinking_raw) || thinking_raw.is_null()) {
        thinking_raw.clone()
    } else if js_truthy(&effort) {
        let mut out = Map::new();
        out.insert("type".into(), Value::from("enabled"));
        out.insert("effort".into(), units_value(&string_coerce(&effort)));
        Value::Object(out)
    } else {
        Value::Null
    };

    let mut tools_object = Map::new();
    tools_object.insert("client".into(), Value::Array(client_tools));
    tools_object.insert("server".into(), Value::Array(server_tools));

    let mut out = Map::new();
    out.insert("protocol".into(), Value::from("anthropic"));
    out.insert("requestedModel".into(), model);
    out.insert("publicModel".into(), public_model);
    out.insert(
        "system".into(),
        Value::Array(normalize_system(&js_get(&body, "system"))),
    );
    out.insert("messages".into(), Value::Array(messages));
    out.insert("attachments".into(), Value::Array(attachments));
    out.insert("tools".into(), Value::Object(tools_object));
    out.insert(
        "toolChoice".into(),
        nullish_or(&js_get(&body, "tool_choice"), {
            let mut auto = Map::new();
            auto.insert("type".into(), Value::from("auto"));
            Value::Object(auto)
        }),
    );
    out.insert("metadata".into(), metadata);
    out.insert("stream".into(), stream);
    out.insert("maxOutputTokens".into(), max_output_tokens);
    out.insert("thinking".into(), thinking);
    out.insert("invalidToolTypes".into(), Value::Array(invalid_tool_types));
    out.insert("rawBody".into(), clone(&body));
    Ok(Value::Object(out))
}

/// Port of `buildAnthropicResponse` (`src/anthropic.js:81`).
pub fn build_anthropic_response(
    normalized_request: serde_json::Value,
    session_result: serde_json::Value,
) -> Result<serde_json::Value, String> {
    // The object literal evaluates in order: `id`, `type`, `role`, `model`, `content`,
    // `stop_reason`, `stop_sequence`, `usage`.
    let id = random_id("msg");
    let public_model = read_prop(&normalized_request, "publicModel")?;
    let model = if js_truthy(&public_model) {
        public_model
    } else {
        read_prop(&normalized_request, "requestedModel")?
    };
    let content_blocks = read_prop(&session_result, "contentBlocks")?;
    let content = if let Some(items) = content_blocks.as_array() {
        let mut blocks = Vec::new();
        for block in items {
            blocks.push(block_to_anthropic(block)?);
        }
        Value::Array(blocks)
    } else if js::is_undefined(&content_blocks) || content_blocks.is_null() {
        return Err(read_prop_error(&content_blocks, "map"));
    } else {
        return Err(type_error(
            "sessionResult.contentBlocks.map is not a function",
        ));
    };
    let stop_reason = js_get(&session_result, "stopReason");
    let usage = response_usage(&session_result)?;

    let mut out = Map::new();
    out.insert("id".into(), Value::from(id));
    out.insert("type".into(), Value::from("message"));
    out.insert("role".into(), Value::from("assistant"));
    out.insert("model".into(), model);
    out.insert("content".into(), content);
    out.insert("stop_reason".into(), stop_reason);
    out.insert("stop_sequence".into(), Value::Null);
    out.insert("usage".into(), usage);
    Ok(Value::Object(out))
}

/// The `TypeError` text for `.map` on `undefined` or `null`.
fn read_prop_error(v: &Value, key: &str) -> String {
    type_error(&format!(
        "Cannot read properties of {} (reading '{key}')",
        if v.is_null() { "null" } else { "undefined" }
    ))
}
