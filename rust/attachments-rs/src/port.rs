//! The Rust port of `src/attachments.js`.
//!
//! Every exported function reproduces the JavaScript exactly: same key order, same error
//! text, same error class. Values JSON cannot express travel as single-key markers
//! (`{"$undefined":true}`, `{"$utf16":[...]}`, `{"$num":"NaN"}`) which this file reads and
//! emits verbatim; `index.cjs` revives them.

#![forbid(unsafe_code)]

use serde_json::{Map, Value};

use crate::js;

// ----------------------------------------------------------------------------------------------
// JavaScript value helpers
// ----------------------------------------------------------------------------------------------

fn js_typeof(v: &Value) -> &'static str {
    match v {
        Value::Null => "object",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "object",
        Value::Object(_) if js::is_undefined(v) => "undefined",
        Value::Object(_) if js::string_units(v).is_some() => "string",
        Value::Object(_) => "object",
    }
}

fn js_truthy(v: &Value) -> bool {
    if js::is_undefined(v) {
        return false;
    }
    if let Some(units) = js::string_units(v) {
        return !units.is_empty();
    }
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => {
            let x = n.as_f64().unwrap_or(f64::NAN);
            x != 0.0 && !x.is_nan()
        }
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

fn js_get(v: &Value, key: &str) -> Value {
    match v {
        Value::Object(o) => o.get(key).cloned().unwrap_or_else(js::undefined),
        _ => js::undefined(),
    }
}

fn push_str(out: &mut Vec<u16>, s: &str) {
    out.extend(s.encode_utf16());
}

fn push_units(out: &mut Vec<u16>, units: &[u16]) {
    out.extend_from_slice(units);
}

fn units_to_string(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

/// JavaScript `String(v)` as UTF-16 code units.
fn js_to_units(v: &Value) -> Vec<u16> {
    if js::is_undefined(v) {
        let mut out = Vec::new();
        push_str(&mut out, "undefined");
        return out;
    }
    if let Some(units) = js::string_units(v) {
        return units;
    }
    let mut out = Vec::new();
    match v {
        Value::Null => push_str(&mut out, "null"),
        Value::Bool(b) => push_str(&mut out, if *b { "true" } else { "false" }),
        Value::Number(n) => push_str(
            &mut out,
            &js::number_to_string(n.as_f64().unwrap_or(f64::NAN)),
        ),
        Value::String(s) => push_str(&mut out, s),
        Value::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    push_str(&mut out, ",");
                }
                let units = js_to_units(item);
                push_units(&mut out, &units);
            }
        }
        _ => push_str(&mut out, "[object Object]"),
    }
    out
}

fn to_display(v: &Value) -> String {
    units_to_string(&js_to_units(v))
}

fn unit_is_ws(u: u16) -> bool {
    matches!(
        u,
        0x09 | 0x0a | 0x0b | 0x0c | 0x0d | 0x20 | 0xa0 | 0x1680 | 0x2000
            ..=0x200a | 0x2028 | 0x2029 | 0x205f | 0x3000 | 0xfeff
    )
}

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

/// JavaScript `cleanText`: `typeof value === "string" ? value.trim() : ""`.
fn clean_text(v: &Value) -> Vec<u16> {
    match js::string_units(v) {
        Some(units) => trim_units(&units),
        None => Vec::new(),
    }
}

fn value_str_eq(v: &Value, expected: &str) -> bool {
    match js::string_units(v) {
        Some(units) => units_to_string(&units) == expected,
        None => false,
    }
}

fn first_truthy(values: &[Value]) -> Value {
    for value in values {
        if js_truthy(value) {
            return value.clone();
        }
    }
    js::undefined()
}

fn is_plain_object(v: &Value) -> bool {
    js_truthy(v) && js_typeof(v) == "object" && !v.is_array()
}

// ----------------------------------------------------------------------------------------------
// Buffer base64, and URL
// ----------------------------------------------------------------------------------------------

const B64_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// `Buffer.from(text, "base64")`: characters outside the alphabet are ignored.
fn buffer_from_base64(text: &str) -> Vec<u8> {
    let mut accumulator: u32 = 0;
    let mut bits = 0u32;
    let mut out = Vec::new();
    for b in text.bytes() {
        let value = match b {
            b'A'..=b'Z' => (b - b'A') as u32,
            b'a'..=b'z' => (b - b'a') as u32 + 26,
            b'0'..=b'9' => (b - b'0') as u32 + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        accumulator = (accumulator << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((accumulator >> bits) & 0xff) as u8);
        }
    }
    out
}

/// `buffer.toString("base64")`.
fn buffer_to_base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let group = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64_ALPHABET[((group >> 18) & 63) as usize] as char);
        out.push(B64_ALPHABET[((group >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            B64_ALPHABET[((group >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64_ALPHABET[(group & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

/// JavaScript `decodeURIComponent`.
fn decode_uri_component(text: &str) -> Result<String, String> {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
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
        let high = match (bytes[i + 1] as char).to_digit(16) {
            Some(d) => d,
            None => return Err("URIError: URI malformed".to_string()),
        };
        let low = match (bytes[i + 2] as char).to_digit(16) {
            Some(d) => d,
            None => return Err("URIError: URI malformed".to_string()),
        };
        out.push((high * 16 + low) as u8);
        i += 3;
    }
    String::from_utf8(out).map_err(|_| "URIError: URI malformed".to_string())
}

struct ParsedUrl {
    protocol: String,
    host: String,
    port: Option<u32>,
    path: String,
    query: Option<String>,
    fragment: Option<String>,
}

/// WHATWG `new URL(value)` closely enough for `protocol`, `hostname`, `port` and `pathname`.
fn parse_url(text: &str) -> Option<ParsedUrl> {
    let colon = text.find(':')?;
    let scheme = &text[..colon];
    if scheme.is_empty()
        || !scheme
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
    {
        return None;
    }
    if !scheme
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '+' || c == '.' || c == '-')
    {
        return None;
    }
    let protocol = format!("{}:", scheme.to_lowercase());
    let rest = &text[colon + 1..];
    if protocol == "http:" || protocol == "https:" {
        // A special scheme ignores the slashes that follow it.
        let rest = rest.trim_start_matches('/');
        let mut end = rest.len();
        for (i, c) in rest.char_indices() {
            if c == '/' || c == '?' || c == '#' {
                end = i;
                break;
            }
        }
        let authority = &rest[..end];
        let tail = &rest[end..];
        let (host, port_text) = match authority.rfind(':') {
            Some(i) => (&authority[..i], Some(&authority[i + 1..])),
            None => (authority, None),
        };
        let mut port = None;
        if let Some(p) = port_text
            && !p.is_empty()
            && p.chars().all(|c| c.is_ascii_digit())
        {
            port = p.parse::<u32>().ok();
        }
        let mut path = String::new();
        let mut query: Option<String> = None;
        let mut fragment: Option<String> = None;
        #[derive(PartialEq)]
        enum Target {
            Path,
            Query,
            Fragment,
        }
        let mut target = Target::Path;
        for c in tail.chars() {
            match c {
                '?' if target == Target::Path => {
                    query = Some(String::new());
                    target = Target::Query;
                }
                '#' if target != Target::Fragment => {
                    fragment = Some(String::new());
                    target = Target::Fragment;
                }
                _ => match target {
                    Target::Query => {
                        if let Some(query) = query.as_mut() {
                            query.push(c);
                        }
                    }
                    Target::Fragment => {
                        if let Some(fragment) = fragment.as_mut() {
                            fragment.push(c);
                        }
                    }
                    Target::Path => path.push(c),
                },
            }
        }
        return Some(ParsedUrl {
            protocol,
            host: host.to_lowercase(),
            port,
            path,
            query,
            fragment,
        });
    }
    Some(ParsedUrl {
        protocol,
        host: String::new(),
        port: None,
        path: rest.to_string(),
        query: None,
        fragment: None,
    })
}

/// `parsed.toString()` for the values this port feeds back out.
fn url_to_string(url: &ParsedUrl) -> String {
    let mut out = url.protocol.clone();
    if url.protocol == "http:" || url.protocol == "https:" {
        out.push_str("//");
        out.push_str(&url.host);
        if let Some(port) = url.port {
            let default = if url.protocol == "http:" { 80 } else { 443 };
            if port != default {
                out.push_str(&format!(":{port}"));
            }
        }
        if !url.path.is_empty() {
            if !url.path.starts_with('/') {
                out.push('/');
            }
            out.push_str(&url.path);
        }
        if let Some(query) = &url.query {
            out.push('?');
            out.push_str(query);
        }
        if let Some(fragment) = &url.fragment {
            out.push('#');
            out.push_str(fragment);
        }
        return out;
    }
    out.push_str(&url.path);
    out
}

// ----------------------------------------------------------------------------------------------
// The attachment pipeline from src/attachments.js
// ----------------------------------------------------------------------------------------------

const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "webp", "gif"];
const EXTRA_EXTENSIONS: &[&str] = &[
    "txt", "md", "json", "js", "ts", "tsx", "jsx", "css", "html", "xml", "csv", "pdf", "docx",
    "ppt", "pptx", "xls", "xlsx", "epub",
];

const MIME_EXTENSION_MAP: &[(&str, &str)] = &[
    ("image/png", "png"),
    ("image/jpeg", "jpg"),
    ("image/jpg", "jpg"),
    ("image/webp", "webp"),
    ("image/gif", "gif"),
    ("text/plain", "txt"),
    ("text/markdown", "md"),
    ("application/json", "json"),
    ("text/json", "json"),
    ("text/javascript", "js"),
    ("application/javascript", "js"),
    ("application/x-javascript", "js"),
    ("text/typescript", "ts"),
    ("application/typescript", "ts"),
    ("text/css", "css"),
    ("text/html", "html"),
    ("application/xhtml+xml", "html"),
    ("application/xml", "xml"),
    ("text/xml", "xml"),
    ("text/csv", "csv"),
    ("application/pdf", "pdf"),
    (
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "docx",
    ),
    ("application/vnd.ms-powerpoint", "ppt"),
    (
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "pptx",
    ),
    ("application/vnd.ms-excel", "xls"),
    (
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "xlsx",
    ),
    ("application/epub+zip", "epub"),
];

const MAX_ATTACHMENTS: usize = 5;
const MAX_ATTACHMENT_BYTES: f64 = 20.0 * 1024.0 * 1024.0;
const MAX_TOTAL_ATTACHMENT_BYTES: f64 = 100.0 * 1024.0 * 1024.0;
const MAX_GIF_BYTES: f64 = 2.0 * 1024.0 * 1024.0;

/// `EXTENSION_MIME_MAP`, the inverse of the table above.
fn extension_mime_map() -> Vec<(String, String)> {
    MIME_EXTENSION_MAP
        .iter()
        .map(|(mime, ext)| (ext.to_string(), mime.to_string()))
        .collect()
}

fn is_allowed_extension(extension: &str) -> bool {
    IMAGE_EXTENSIONS.contains(&extension) || EXTRA_EXTENSIONS.contains(&extension)
}

/// JavaScript `normalizeMimeType`: trim, lowercase, then keep everything before the first `;`.
fn normalize_mime_type(v: &Value) -> Vec<u16> {
    let text = clean_text(v);
    if text.is_empty() {
        return Vec::new();
    }
    let lowered = units_to_string(&text).to_lowercase();
    let head = lowered.split(';').next().unwrap_or("").trim();
    head.encode_utf16().collect()
}

fn extension_from_mime_type(v: &Value) -> String {
    let normalized = normalize_mime_type(v);
    let key = units_to_string(&normalized);
    MIME_EXTENSION_MAP
        .iter()
        .find(|(mime, _)| *mime == key)
        .map(|(_, ext)| ext.to_string())
        .unwrap_or_default()
}

fn mime_type_from_extension(extension: &str) -> String {
    let key = extension.trim().to_lowercase();
    extension_mime_map()
        .iter()
        .find(|(ext, _)| *ext == key)
        .map(|(_, mime)| mime.clone())
        .unwrap_or_default()
}

/// JavaScript `basenameFromUrl`.
fn basename_from_url(v: &Value) -> Vec<u16> {
    let text = units_to_string(&clean_text(v));
    let parsed = match parse_url(&text) {
        Some(parsed) => parsed,
        None => return Vec::new(),
    };
    let name = parsed
        .path
        .split('/')
        .rfind(|part| !part.is_empty())
        .unwrap_or("");
    match decode_uri_component(name) {
        Ok(decoded) => trim_units(&decoded.encode_utf16().collect::<Vec<u16>>()),
        Err(_) => Vec::new(),
    }
}

/// JavaScript `extensionFromFilename`, the capture of `/\.([^.\\/]+)$/`.
fn extension_from_filename(v: &Value) -> String {
    let text = clean_text(v);
    let chars: Vec<char> = text
        .iter()
        .map(|&u| char::from_u32(u.into()).unwrap_or('\0'))
        .collect();
    let last_dot = chars.iter().rposition(|c| *c == '.');
    let Some(index) = last_dot else {
        return String::new();
    };
    let tail: String = chars[index + 1..].iter().collect();
    if tail.is_empty() || tail.chars().any(|c| c == '.' || c == '/' || c == '\\') {
        return String::new();
    }
    tail.to_lowercase()
}

/// JavaScript `safeFilename(value, fallback)`.
fn safe_filename(v: &Value, fallback: &str) -> Vec<u16> {
    let name = clean_text(v);
    let mut out: Vec<u16> = Vec::new();
    let mut in_run = false;
    for &u in &name {
        if matches!(
            u,
            0x5c | 0x2f | 0x3a | 0x22 | 0x2a | 0x3f | 0x3c | 0x3e | 0x7c
        ) {
            if !in_run {
                out.push(0x5f);
                in_run = true;
            }
            continue;
        }
        in_run = false;
        out.push(u);
    }
    if out.is_empty() {
        return fallback.encode_utf16().collect();
    }
    out
}

/// JavaScript `ensureFilenameExtension(filename, extension)`.
fn ensure_filename_extension(filename: &Value, extension: &str) -> Vec<u16> {
    let name = clean_text(filename);
    if name.is_empty() {
        return format!("attachment.{extension}").encode_utf16().collect();
    }
    if !extension_from_filename(&js::utf16_string(&name)).is_empty() {
        return name;
    }
    let mut out = name.clone();
    out.push(0x2e);
    push_str(&mut out, extension);
    out
}

/// JavaScript `ensureAllowedExtension`.
fn ensure_allowed_extension(extension: &str, filename: &Value) -> Result<(), String> {
    if extension.is_empty() || !is_allowed_extension(extension) {
        let shown_extension = if extension.is_empty() {
            "unknown"
        } else {
            extension
        };
        let shown_filename = if clean_text(filename).is_empty() {
            "attachment".to_string()
        } else {
            units_to_string(&clean_text(filename))
        };
        return Err(format!(
            "Unsupported attachment type '{shown_extension}' for '{shown_filename}'."
        ));
    }
    Ok(())
}

/// JavaScript `isLocalPath`.
fn is_local_path(v: &Value) -> bool {
    let text = units_to_string(&clean_text(v));
    if text.len() >= 5 && text[..5].eq_ignore_ascii_case("file:") {
        return true;
    }
    let chars: Vec<char> = text.chars().collect();
    if chars.len() >= 3
        && chars[0].is_ascii_alphabetic()
        && chars[1] == ':'
        && (chars[2] == '/' || chars[2] == '\\')
    {
        return true;
    }
    if chars.len() >= 2 && chars[0] == '\\' && chars[1] == '\\' {
        return true;
    }
    if !chars.is_empty() && chars[0] == '/' && (chars.len() == 1 || chars[1] != '/') {
        return true;
    }
    false
}

struct ParsedDataUrl {
    mime_type: Vec<u16>,
    bytes: String,
    size_bytes: f64,
}

/// JavaScript `parseDataUrl`.
fn parse_data_url(v: &Value) -> Result<ParsedDataUrl, String> {
    let text = clean_text(v);
    let units = js::string_units(&js::utf16_string(&text)).unwrap_or_default();
    let comma = match units.iter().position(|&u| u == 0x2c) {
        Some(index) => index,
        None => return Err("Attachment data URL is malformed.".to_string()),
    };
    let prefix: Vec<u16> = "data:".encode_utf16().collect();
    let prefix_len = prefix.len();
    if units.len() < prefix_len + 1 || comma < prefix_len || units[..prefix_len] != prefix[..] {
        return Err("Attachment data URL is malformed.".to_string());
    }
    let meta = &units[prefix_len..comma];
    let mut parts: Vec<Vec<u16>> = Vec::new();
    let mut current: Vec<u16> = Vec::new();
    for &u in meta {
        if u == 0x3b {
            if !current.is_empty() {
                parts.push(current.clone());
            }
            current.clear();
        } else {
            current.push(u);
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    let is_base64 = parts
        .iter()
        .any(|part| units_to_string(part).to_lowercase() == "base64");
    let mime_source = parts
        .iter()
        .find(|part| units_to_string(part).contains('/'))
        .cloned()
        .unwrap_or_default();
    let mime_type = normalize_mime_type(&js::utf16_string(&mime_source));
    let data: Vec<u16> = units[comma + 1..].to_vec();

    if is_base64 {
        let compact: Vec<u16> = data.iter().copied().filter(|&u| !unit_is_ws(u)).collect();
        let mut shaped = !compact.is_empty() && compact.len() % 4 != 1;
        let mut equals = 0;
        for &u in &compact {
            if u == 0x3d {
                equals += 1;
                if equals > 2 {
                    shaped = false;
                    break;
                }
            } else if equals > 0
                || !(u <= 0x7f && ((u as u8).is_ascii_alphanumeric() || u == 0x2b || u == 0x2f))
            {
                shaped = false;
                break;
            }
        }
        if !shaped {
            return Err("Attachment data URL has no content.".to_string());
        }
        let decoded = buffer_from_base64(&units_to_string(&compact));
        if decoded.is_empty() {
            return Err("Attachment data URL has no content.".to_string());
        }
        Ok(ParsedDataUrl {
            mime_type,
            bytes: buffer_to_base64(&decoded),
            size_bytes: decoded.len() as f64,
        })
    } else {
        let data_text = units_to_string(&data);
        let decoded = decode_uri_component(&data_text)?.into_bytes();
        if decoded.is_empty() {
            return Err("Attachment data URL has no content.".to_string());
        }
        Ok(ParsedDataUrl {
            mime_type,
            bytes: buffer_to_base64(&decoded),
            size_bytes: decoded.len() as f64,
        })
    }
}

/// JavaScript `validateAttachmentSize`.
fn validate_attachment_size(filename: &Value, size_bytes: f64) -> Result<(), String> {
    if !size_bytes.is_finite() {
        return Ok(());
    }
    let name = to_display(filename);
    if size_bytes > MAX_ATTACHMENT_BYTES {
        return Err(format!(
            "Attachment '{name}' exceeds the 20 MiB per-file limit."
        ));
    }
    if extension_from_filename(filename) == "gif" && size_bytes > MAX_GIF_BYTES {
        return Err(format!(
            "GIF attachment '{name}' exceeds the 2 MiB GIF limit."
        ));
    }
    Ok(())
}

fn attachment_kind(preferred_kind: &str, extension: &str, mime_type: &Value) -> &'static str {
    if preferred_kind == "image" {
        return "image";
    }
    let normalized = units_to_string(&normalize_mime_type(mime_type));
    if IMAGE_EXTENSIONS.contains(&extension) || normalized.starts_with("image/") {
        return "image";
    }
    "document"
}

fn ensure_compatible_kind(
    preferred_kind: &str,
    extension: &str,
    filename: &Value,
) -> Result<(), String> {
    if preferred_kind != "image" {
        return Ok(());
    }
    if !IMAGE_EXTENSIONS.contains(&extension) {
        let shown = if clean_text(filename).is_empty() {
            "attachment".to_string()
        } else {
            units_to_string(&clean_text(filename))
        };
        return Err(format!(
            "Image attachment '{shown}' must use png, jpg, jpeg, webp, or gif."
        ));
    }
    Ok(())
}

/// JavaScript `normalizeSourceUrl`.
fn normalize_source_url(v: &Value) -> Result<Vec<u16>, String> {
    let text = clean_text(v);
    if text.is_empty() {
        return Err("Attachment URL is empty.".to_string());
    }
    if is_local_path(v) {
        return Err(
            "Local file paths are not supported for attachments; use data:, http:, or https: URLs."
                .to_string(),
        );
    }
    let parsed = match parse_url(&units_to_string(&text)) {
        Some(parsed) => parsed,
        None => return Err("Attachment source must be a data:, http:, or https: URL.".to_string()),
    };
    if parsed.protocol != "http:" && parsed.protocol != "https:" {
        return Err("Attachment source must be a data:, http:, or https: URL.".to_string());
    }
    Ok(url_to_string(&parsed).encode_utf16().collect())
}

/// JavaScript `rejectFileId`.
fn reject_file_id(v: &Value) -> Result<(), String> {
    if js_truthy(v) && js_typeof(v) == "object" && !clean_text(&js_get(v, "file_id")).is_empty() {
        return Err(
            "OpenAI file_id attachments are not supported by this local gateway; send file_data or file_url instead."
                .to_string(),
        );
    }
    Ok(())
}

/// JavaScript `normalizeAttachmentCandidate`.
fn normalize_attachment_candidate_impl(candidate: &Value) -> Result<Option<Value>, String> {
    if js_typeof(candidate) != "object" || !js_truthy(candidate) {
        return Ok(None);
    }
    reject_file_id(candidate)?;

    let preferred_kind = if value_str_eq(&js_get(candidate, "kind"), "image") {
        "image"
    } else {
        "document"
    };
    let filename_hint = clean_text(&first_truthy(&[
        js_get(candidate, "filename"),
        js_get(candidate, "name"),
        js_get(candidate, "title"),
    ]));
    let mime_source = first_truthy(&[
        js_get(candidate, "mimeType"),
        js_get(candidate, "media_type"),
    ]);
    let mut mime_type = normalize_mime_type(&mime_source);
    let extension;
    let mut filename = js::utf16_string(&filename_hint);

    if value_str_eq(&js_get(candidate, "source"), "data") {
        let parsed = parse_data_url(&js_get(candidate, "data"))?;
        let combined = first_truthy(&[
            js::utf16_string(&mime_type),
            js::utf16_string(&parsed.mime_type),
        ]);
        mime_type = normalize_mime_type(&combined);
        extension = {
            let from_name = extension_from_filename(&filename);
            if !from_name.is_empty() {
                from_name
            } else {
                extension_from_mime_type(&js::utf16_string(&mime_type))
            }
        };
        ensure_allowed_extension(&extension, &filename)?;
        ensure_compatible_kind(preferred_kind, &extension, &filename)?;
        filename = js::utf16_string(&ensure_filename_extension(
            &js::utf16_string(&safe_filename(
                &filename,
                if preferred_kind == "image" {
                    "image"
                } else {
                    "attachment"
                },
            )),
            &extension,
        ));

        let mime_out = if mime_type.is_empty() {
            mime_type_from_extension(&extension)
        } else {
            units_to_string(&mime_type)
        };
        let mut attachment = Map::new();
        attachment.insert(
            "kind".into(),
            Value::from(attachment_kind(
                preferred_kind,
                &extension,
                &js::utf16_string(&mime_type),
            )),
        );
        attachment.insert("filename".into(), filename.clone());
        attachment.insert("mimeType".into(), Value::String(mime_out));
        attachment.insert("source".into(), Value::from("data"));
        attachment.insert("bytes".into(), Value::from(parsed.bytes));
        attachment.insert("sizeBytes".into(), js::number(parsed.size_bytes));
        validate_attachment_size(&filename, parsed.size_bytes)?;
        return Ok(Some(Value::Object(attachment)));
    }

    if value_str_eq(&js_get(candidate, "source"), "url") {
        let url = normalize_source_url(&js_get(candidate, "url"))?;
        let url_filename = basename_from_url(&js::utf16_string(&url));
        filename = js::utf16_string(&safe_filename(&filename, &units_to_string(&url_filename)));
        let from_name = extension_from_filename(&filename);
        let from_url_name = extension_from_filename(&js::utf16_string(&url_filename));
        extension = if !from_name.is_empty() {
            from_name
        } else if !from_url_name.is_empty() {
            from_url_name
        } else {
            extension_from_mime_type(&js::utf16_string(&mime_type))
        };
        ensure_allowed_extension(&extension, &filename)?;
        ensure_compatible_kind(preferred_kind, &extension, &filename)?;
        filename = js::utf16_string(&ensure_filename_extension(&filename, &extension));

        let mime_out = if mime_type.is_empty() {
            mime_type_from_extension(&extension)
        } else {
            units_to_string(&mime_type)
        };
        let mut attachment = Map::new();
        attachment.insert(
            "kind".into(),
            Value::from(attachment_kind(
                preferred_kind,
                &extension,
                &js::utf16_string(&mime_type),
            )),
        );
        attachment.insert("filename".into(), filename.clone());
        attachment.insert("mimeType".into(), Value::String(mime_out));
        attachment.insert("source".into(), Value::from("url"));
        attachment.insert("url".into(), js::utf16_string(&url));
        attachment.insert("sourceUrl".into(), js::utf16_string(&url));
        return Ok(Some(Value::Object(attachment)));
    }

    Ok(None)
}

/// JavaScript `stringCandidate(value, options)`.
fn string_candidate(
    value: &Value,
    mut options: Map<String, Value>,
) -> Result<Option<Value>, String> {
    let text = clean_text(value);
    if text.is_empty() {
        return Ok(None);
    }
    let text_value = js::utf16_string(&text);
    let prefix: Vec<u16> = "data:".encode_utf16().collect();
    let starts_with_data = text.len() >= prefix.len() && text[..prefix.len()] == prefix[..];
    options.insert(
        "source".into(),
        Value::from(if starts_with_data { "data" } else { "url" }),
    );
    if starts_with_data {
        options.insert("data".into(), text_value);
    } else {
        options.insert("url".into(), text_value);
    }
    normalize_attachment_candidate_impl(&Value::Object(options))
}

/// JavaScript `urlFromImageUrl`.
fn url_from_image_url(v: &Value) -> Result<Value, String> {
    if js_typeof(v) == "string" {
        return Ok(v.clone());
    }
    if js_truthy(v) && js_typeof(v) == "object" {
        reject_file_id(v)?;
        let url = js_get(v, "url");
        if js_truthy(&url) {
            return Ok(url);
        }
        let href = js_get(v, "href");
        if js_truthy(&href) {
            return Ok(href);
        }
        return Ok(Value::String(String::new()));
    }
    Ok(Value::String(String::new()))
}

/// JavaScript `{ ...base, ...extra }`.
fn merge_objects(base: &Value, extra: &Value) -> Value {
    let mut out = Map::new();
    for value in [base, extra] {
        if let Some(entries) = value.as_object() {
            for (key, item) in entries {
                out.insert(key.clone(), item.clone());
            }
        }
    }
    Value::Object(out)
}

/// JavaScript `valueFromFileBlock(block)`.
fn value_from_file_block(block: &Value) -> Result<Option<Value>, String> {
    reject_file_id(block)?;
    let nested = first_truthy(&[
        js_get(block, "file"),
        js_get(block, "document"),
        js_get(block, "input_file"),
    ]);
    reject_file_id(&nested)?;
    let carrier = if js_truthy(&nested) && js_typeof(&nested) == "object" {
        merge_objects(block, &nested)
    } else {
        block.clone()
    };

    let source = js_get(&carrier, "source");
    if js_truthy(&source) && js_typeof(&source) == "object" {
        reject_file_id(&source)?;
        let filename = first_truthy(&[
            js_get(&carrier, "filename"),
            js_get(&carrier, "name"),
            js_get(&carrier, "title"),
        ]);
        if value_str_eq(&js_get(&source, "type"), "base64")
            && !clean_text(&js_get(&source, "data")).is_empty()
        {
            let media_type = first_truthy(&[
                js_get(&source, "media_type"),
                js_get(&carrier, "media_type"),
                js_get(&carrier, "mimeType"),
            ]);
            let media_type = if js_truthy(&media_type) {
                media_type
            } else {
                Value::String("application/octet-stream".to_string())
            };
            let mut value = "data:".encode_utf16().collect::<Vec<u16>>();
            push_units(&mut value, &js_to_units(&media_type));
            push_str(&mut value, ";base64,");
            push_units(&mut value, &js_to_units(&js_get(&source, "data")));
            let mut found = Map::new();
            found.insert("source".into(), Value::from("data"));
            found.insert("value".into(), js::utf16_string(&value));
            found.insert("filename".into(), filename);
            found.insert("mimeType".into(), media_type);
            return Ok(Some(Value::Object(found)));
        }
        if value_str_eq(&js_get(&source, "type"), "url")
            && !clean_text(&js_get(&source, "url")).is_empty()
        {
            let mut found = Map::new();
            found.insert("source".into(), Value::from("url"));
            found.insert("value".into(), js_get(&source, "url"));
            found.insert("filename".into(), filename);
            found.insert(
                "mimeType".into(),
                first_truthy(&[
                    js_get(&source, "media_type"),
                    js_get(&carrier, "media_type"),
                    js_get(&carrier, "mimeType"),
                ]),
            );
            return Ok(Some(Value::Object(found)));
        }
    }

    let file_data = clean_text(&first_truthy(&[
        js_get(&carrier, "file_data"),
        js_get(&carrier, "data"),
        js_get(&carrier, "content"),
    ]));
    let mime_fallback = first_truthy(&[
        js_get(&carrier, "mimeType"),
        js_get(&carrier, "mime_type"),
        js_get(&carrier, "media_type"),
    ]);
    let filename = first_truthy(&[
        js_get(&carrier, "filename"),
        js_get(&carrier, "name"),
        js_get(&carrier, "title"),
    ]);
    if !file_data.is_empty() {
        let mut found = Map::new();
        found.insert("source".into(), Value::from("data"));
        found.insert("value".into(), js::utf16_string(&file_data));
        found.insert("filename".into(), filename);
        found.insert("mimeType".into(), mime_fallback);
        return Ok(Some(Value::Object(found)));
    }

    let file_url_value = js_get(&carrier, "file_url");
    let file_url = if js_typeof(&file_url_value) == "object" && !file_url_value.is_array() {
        first_truthy(&[
            js_get(&file_url_value, "url"),
            js_get(&file_url_value, "href"),
        ])
    } else {
        first_truthy(&[
            file_url_value,
            js_get(&carrier, "url"),
            js_get(&carrier, "href"),
        ])
    };
    if !clean_text(&file_url).is_empty() {
        let mut found = Map::new();
        found.insert("source".into(), Value::from("url"));
        found.insert("value".into(), file_url);
        found.insert("filename".into(), filename);
        found.insert("mimeType".into(), mime_fallback);
        return Ok(Some(Value::Object(found)));
    }

    Ok(None)
}

/// JavaScript `normalizeOpenAiAttachmentPart`.
fn normalize_open_ai_attachment_part_impl(part: &Value) -> Result<Option<Value>, String> {
    if js_typeof(part) != "object" || !js_truthy(part) || part.is_array() {
        return Ok(None);
    }
    let part_type = js_get(part, "type");
    if value_str_eq(&part_type, "input_image") || value_str_eq(&part_type, "image_url") {
        let image_url = url_from_image_url(&first_truthy(&[
            js_get(part, "image_url"),
            js_get(part, "url"),
            js_get(part, "source"),
        ]))?;
        if !js_truthy(&image_url) {
            return Err("Image attachment has no image_url.".to_string());
        }
        let mut options = Map::new();
        options.insert("kind".into(), Value::from("image"));
        options.insert(
            "filename".into(),
            first_truthy(&[
                js_get(part, "filename"),
                js_get(part, "name"),
                js_get(part, "title"),
            ]),
        );
        options.insert(
            "mimeType".into(),
            first_truthy(&[
                js_get(part, "mimeType"),
                js_get(part, "mime_type"),
                js_get(part, "media_type"),
            ]),
        );
        return string_candidate(&image_url, options);
    }
    if value_str_eq(&part_type, "input_file")
        || value_str_eq(&part_type, "file")
        || value_str_eq(&part_type, "document")
    {
        let found = match value_from_file_block(part)? {
            Some(found) => found,
            None => {
                return Err("File attachment requires file_data or file_url.".to_string());
            }
        };
        let source = js_get(&found, "source");
        let mut candidate = Map::new();
        candidate.insert("kind".into(), Value::from("document"));
        candidate.insert("filename".into(), js_get(&found, "filename"));
        candidate.insert("mimeType".into(), js_get(&found, "mimeType"));
        candidate.insert("source".into(), source.clone());
        if value_str_eq(&source, "data") {
            candidate.insert("data".into(), js_get(&found, "value"));
        } else {
            candidate.insert("url".into(), js_get(&found, "value"));
        }
        return normalize_attachment_candidate_impl(&Value::Object(candidate));
    }
    Ok(None)
}

fn is_open_ai_attachment_part_value(part: &Value) -> bool {
    if js_typeof(part) != "object" || !js_truthy(part) || part.is_array() {
        return false;
    }
    let part_type = js_get(part, "type");
    ["input_image", "image_url", "input_file", "file", "document"]
        .iter()
        .any(|kind| value_str_eq(&part_type, kind))
}

/// JavaScript `normalizeAnthropicAttachmentBlock(block)`.
fn normalize_anthropic_attachment_block_impl(block: &Value) -> Result<Option<Value>, String> {
    if !is_plain_object(block) {
        return Ok(None);
    }
    let block_type = js_get(block, "type");
    if !value_str_eq(&block_type, "image") && !value_str_eq(&block_type, "document") {
        return Ok(None);
    }
    let type_name = to_display(&block_type);
    let source = js_get(block, "source");
    if !js_truthy(&source) || js_typeof(&source) != "object" {
        return Err(format!("{type_name} attachment requires a source object."));
    }
    reject_file_id(&source)?;

    let filename = first_truthy(&[
        js_get(block, "filename"),
        js_get(block, "name"),
        js_get(block, "title"),
    ]);
    let mime = first_truthy(&[
        js_get(&source, "media_type"),
        js_get(block, "media_type"),
        js_get(block, "mimeType"),
    ]);
    let kind = if type_name == "image" {
        "image"
    } else {
        "document"
    };

    if value_str_eq(&js_get(&source, "type"), "base64") {
        let media = first_truthy(&[
            js_get(&source, "media_type"),
            js_get(block, "media_type"),
            Value::String("application/octet-stream".to_string()),
        ]);
        let data = first_truthy(&[js_get(&source, "data"), Value::String(String::new())]);
        let mut candidate = Map::new();
        candidate.insert("kind".into(), Value::from(kind));
        candidate.insert("filename".into(), filename);
        candidate.insert("mimeType".into(), mime);
        candidate.insert("source".into(), Value::from("data"));
        candidate.insert(
            "data".into(),
            Value::from(format!(
                "data:{};base64,{}",
                to_display(&media),
                to_display(&data)
            )),
        );
        return normalize_attachment_candidate_impl(&Value::Object(candidate));
    }

    if value_str_eq(&js_get(&source, "type"), "url") {
        let mut candidate = Map::new();
        candidate.insert("kind".into(), Value::from(kind));
        candidate.insert("filename".into(), filename);
        candidate.insert("mimeType".into(), mime);
        candidate.insert("source".into(), Value::from("url"));
        candidate.insert("url".into(), js_get(&source, "url"));
        return normalize_attachment_candidate_impl(&Value::Object(candidate));
    }

    Err(format!(
        "{type_name} attachment source must be base64 or URL."
    ))
}

fn is_anthropic_attachment_block_value(block: &Value) -> bool {
    is_plain_object(block)
        && (value_str_eq(&js_get(block, "type"), "image")
            || value_str_eq(&js_get(block, "type"), "document"))
}

/// JavaScript `collect(value, normalizer)`.
fn collect(
    value: &Value,
    normalizer: &dyn Fn(&Value) -> Result<Option<Value>, String>,
) -> Result<Vec<Value>, String> {
    if !js_truthy(value) {
        return Ok(Vec::new());
    }
    if value.is_array() {
        let mut out = Vec::new();
        for entry in value.as_array().cloned().unwrap_or_default() {
            out.extend(collect(&entry, normalizer)?);
        }
        return Ok(out);
    }
    if js_typeof(value) != "object" {
        return Ok(Vec::new());
    }
    if let Some(attachment) = normalizer(value)? {
        return Ok(vec![attachment]);
    }
    let mut attachments = Vec::new();
    let content = js_get(value, "content");
    if content.is_array() {
        attachments.extend(collect(&content, normalizer)?);
    }
    let messages = js_get(value, "messages");
    if messages.is_array() {
        attachments.extend(collect(&messages, normalizer)?);
    }
    Ok(attachments)
}

/// JavaScript `validateAttachmentSet(attachments)`.
fn validate_attachment_set_value(attachments: &Value) -> Result<Value, String> {
    if attachments.is_null() {
        return Err("TypeError: Cannot read properties of null (reading 'length')".to_string());
    }
    let length = match attachments {
        Value::Array(items) => Some(items.len()),
        v => js::string_units(v).map(|u| u.len()),
    };
    let Some(length) = length else {
        // `.length` is `undefined` (no throw), then `for (… of attachments)` is not iterable.
        return Err("TypeError: attachments is not iterable".to_string());
    };
    if length > MAX_ATTACHMENTS {
        return Err(format!(
            "Too many attachments: maximum {MAX_ATTACHMENTS} files are supported."
        ));
    }

    let mut total_bytes = 0.0f64;
    match attachments {
        Value::Array(items) => {
            for attachment in items {
                let filename = js_get(attachment, "filename");
                let size = js::as_number(&js_get(attachment, "sizeBytes")).unwrap_or(f64::NAN);
                validate_attachment_size(&filename, size)?;
                if size.is_finite() {
                    total_bytes += size;
                }
            }
        }
        v => {
            for _unit in js::string_units(v).unwrap_or_default() {
                // Each iteration is a one-character string: `filename`/`sizeBytes` are undefined.
                validate_attachment_size(&js::undefined(), f64::NAN)?;
            }
        }
    }

    if total_bytes > MAX_TOTAL_ATTACHMENT_BYTES {
        return Err("Attachments exceed the 100 MiB total size limit.".to_string());
    }
    Ok(attachments.clone())
}

/// `collectChatAttachments(messages)`.
fn collect_chat_attachments_impl(messages: &Value) -> Result<Vec<Value>, String> {
    let mut attachments = Vec::new();
    if let Some(list) = messages.as_array() {
        for message in list {
            attachments.extend(collect(&js_get(message, "content"), &|part| {
                normalize_open_ai_attachment_part_impl(part)
            })?);
        }
    }
    Ok(attachments)
}

/// `collectAnthropicAttachments(messages)`.
fn collect_anthropic_attachments_impl(messages: &Value) -> Result<Vec<Value>, String> {
    let mut attachments = Vec::new();
    if let Some(list) = messages.as_array() {
        for message in list {
            attachments.extend(collect(&js_get(message, "content"), &|block| {
                normalize_anthropic_attachment_block_impl(block)
            })?);
        }
    }
    Ok(attachments)
}

fn attachments_to_value(attachments: Vec<Value>) -> Value {
    Value::Array(attachments)
}

// ----------------------------------------------------------------------------------------------
// Exported functions
// ----------------------------------------------------------------------------------------------

/// Port of `normalizeAttachmentCandidate` (`src/attachments.js:274`).
pub fn normalize_attachment_candidate(candidate: Value) -> Result<Value, String> {
    Ok(normalize_attachment_candidate_impl(&candidate)?.unwrap_or(Value::Null))
}

/// Port of `normalizeOpenAiAttachmentPart` (`src/attachments.js:428`).
pub fn normalize_open_ai_attachment_part(part: Value) -> Result<Value, String> {
    Ok(normalize_open_ai_attachment_part_impl(&part)?.unwrap_or(Value::Null))
}

/// Port of `isOpenAiAttachmentPart` (`src/attachments.js:471`).
pub fn is_open_ai_attachment_part(part: Value) -> Result<Value, String> {
    Ok(Value::Bool(is_open_ai_attachment_part_value(&part)))
}

/// Port of `normalizeChatAttachmentPart` (`src/attachments.js:484`).
pub fn normalize_chat_attachment_part(part: Value) -> Result<Value, String> {
    normalize_open_ai_attachment_part(part)
}

/// Port of `normalizeAnthropicAttachmentBlock` (`src/attachments.js:488`).
pub fn normalize_anthropic_attachment_block(block: Value) -> Result<Value, String> {
    Ok(normalize_anthropic_attachment_block_impl(&block)?.unwrap_or(Value::Null))
}

/// Port of `collectOpenAiAttachments` (`src/attachments.js:561`).
pub fn collect_open_ai_attachments(value: Value) -> Result<Value, String> {
    let collected = collect(&value, &|part| normalize_open_ai_attachment_part_impl(part))?;
    validate_attachment_set_value(&attachments_to_value(collected))
}

/// Port of `collectChatAttachments` (`src/attachments.js:565`).
pub fn collect_chat_attachments(messages: Value) -> Result<Value, String> {
    let collected = collect_chat_attachments_impl(&messages)?;
    validate_attachment_set_value(&attachments_to_value(collected))
}

/// Port of `collectAnthropicAttachments` (`src/attachments.js:573`).
pub fn collect_anthropic_attachments(messages: Value) -> Result<Value, String> {
    let collected = collect_anthropic_attachments_impl(&messages)?;
    validate_attachment_set_value(&attachments_to_value(collected))
}

/// Port of `isAnthropicAttachmentBlock` (`src/attachments.js:581`).
pub fn is_anthropic_attachment_block(block: Value) -> Result<Value, String> {
    Ok(Value::Bool(is_anthropic_attachment_block_value(&block)))
}

/// Port of `validateAttachmentSet` (`src/attachments.js:590`).
pub fn validate_attachment_set(attachments: Value) -> Result<Value, String> {
    validate_attachment_set_value(&attachments)
}

/// Port of `summarizeAttachmentsForPrompt` (`src/attachments.js:747`).
pub fn summarize_attachments_for_prompt(attachments: Value) -> Result<Value, String> {
    let list: Vec<Value> = if !js_truthy(&attachments) {
        Vec::new()
    } else if let Some(items) = attachments.as_array() {
        items.clone()
    } else {
        return Err("TypeError: (attachments || []).map is not a function".to_string());
    };

    let mut out = Vec::with_capacity(list.len());
    for (index, attachment) in list.iter().enumerate() {
        let mut entry = Map::new();
        entry.insert("index".into(), js::number((index + 1) as f64));
        entry.insert("kind".into(), js_get(attachment, "kind"));
        entry.insert("filename".into(), js_get(attachment, "filename"));
        let mime_type = js_get(attachment, "mimeType");
        entry.insert(
            "mime_type".into(),
            if js_truthy(&mime_type) {
                mime_type
            } else {
                Value::Null
            },
        );
        let source = js_get(attachment, "source");
        let source_out = if value_str_eq(&source, "url") {
            Value::from("url")
        } else {
            let original = js_get(attachment, "originalSource");
            if js_truthy(&original) {
                original
            } else {
                Value::from("data")
            }
        };
        entry.insert("source".into(), source_out);
        let size = js::as_number(&js_get(attachment, "sizeBytes"));
        entry.insert(
            "size_bytes".into(),
            match size {
                Some(x) if x.is_finite() => js::number(x),
                _ => Value::Null,
            },
        );
        out.push(Value::Object(entry));
    }
    Ok(Value::Array(out))
}

/// Port of `materializeAttachmentsForUpload` (`src/attachments.js:675`).
///
/// The URL branch needs a live `fetch`; the Rust port cannot call the JS `fetchImpl`, so a URL
/// attachment reports that the download is unavailable rather than reaching the network.
pub async fn materialize_attachments_for_upload(
    attachments: Value,
    arg1: Option<Value>,
) -> Result<Value, String> {
    // `{ fetchImpl = globalThis.fetch } = {}`: an omitted argument is `undefined` and takes the
    // `{}` default; a `null` second argument throws while reading `fetchImpl`.
    let options = match arg1 {
        None => {
            return Err(
                "TypeError: Cannot read properties of null (reading 'fetchImpl')".to_string(),
            );
        }
        Some(v) if js::is_undefined(&v) => Value::Object(Map::new()),
        Some(v) if v.is_null() => {
            return Err(
                "TypeError: Cannot read properties of null (reading 'fetchImpl')".to_string(),
            );
        }
        Some(v) => v,
    };
    let fetch_impl = js_get(&options, "fetchImpl");
    // Absent or undefined `fetchImpl` defaults to `globalThis.fetch` (a function).
    let fetch_is_function = js::is_undefined(&fetch_impl) || js_truthy(&fetch_impl);

    // `for (const attachment of attachments || [])`.
    let mut items: Vec<Value> = Vec::new();
    if js_truthy(&attachments) {
        if let Some(list) = attachments.as_array() {
            items = list.clone();
        } else if let Some(units) = js::string_units(&attachments) {
            // A string iterates by code point; each element is a one-character string.
            for unit in units {
                items.push(js::utf16_string(&[unit]));
            }
        } else {
            return Err("TypeError: (attachments || []) is not iterable".to_string());
        }
    }

    let mut materialized: Vec<Value> = Vec::with_capacity(items.len());
    for attachment in &items {
        let source = js_get(attachment, "source");
        if value_str_eq(&source, "data") {
            materialized.push(attachment.clone());
            continue;
        }
        if !value_str_eq(&source, "url") {
            return Err(format!(
                "Unsupported attachment source '{}'.",
                to_display(&source)
            ));
        }
        if !fetch_is_function {
            return Err("HTTP attachment download is unavailable.".to_string());
        }
        let filename = js_get(attachment, "filename");
        return Err(format!(
            "Attachment '{}' could not be downloaded: network access is unavailable in the Rust port.",
            to_display(&filename)
        ));
    }

    validate_attachment_set_value(&attachments_to_value(materialized))
}
