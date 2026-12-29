//! The Rust port of `src/tabbit-bridge-core.js`.
//!
//! JS semantics are reproduced exactly where the source depends on them: `trim` uses the JS
//! whitespace set, `\b`/`\s`/`\d`/`.` are translated to their JS meanings, template-literal
//! coercion follows `String()`, and the Maps the bundle carries travel as `$map` markers that
//! `index.cjs` revives into real `Map`s.

#![forbid(unsafe_code)]

use fancy_regex::Regex;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use crate::js;

const TABBIT_ID_PREFIX: &str = "tabbit/";
fn priority_model_alias() -> &'static str {
    PRIORITY_MODEL_ALIAS
}

fn route_gateway_id(route: &PriorityRoute) -> String {
    format!("{TABBIT_ID_PREFIX}{}", route.display_name)
}

/// `${TABBIT_ID_PREFIX}priority` (`src/tabbit-bridge-core.js:3`).
const PRIORITY_MODEL_ALIAS: &str = concat!("tabbit/", "priority");
const DEFAULT_ALLOWED_MODELS: [&str; 5] = [
    "Default",
    "GLM-5.3-Flash",
    "MiniMax-M4",
    "DeepSeek-V4.1-Flash-1214",
    "Kimi-K3.2-Flash",
];

/// JS `String.prototype.trim`: WhiteSpace and LineTerminator. Rust's `is_whitespace` misses
/// U+180E and U+FEFF and adds nothing, so the set is spelled out here.
const JS_TRIM_CHARS: &str = "\t\n\u{b}\u{c}\r \u{85}\u{a0}\u{1680}\u{180e}\u{2000}\u{2001}\u{2002}\u{2003}\u{2004}\u{2005}\u{2006}\u{2007}\u{2008}\u{2009}\u{200a}\u{2028}\u{2029}\u{202f}\u{205f}\u{3000}\u{feff}";

fn is_js_whitespace(c: char) -> bool {
    JS_TRIM_CHARS.chars().any(|w| w == c)
}

fn js_trim(value: &str) -> String {
    let start = value
        .char_indices()
        .find(|(_, c)| !is_js_whitespace(*c))
        .map(|(i, _)| i);
    let Some(start) = start else {
        return String::new();
    };
    let end = value
        .char_indices()
        .rev()
        .find(|(_, c)| !is_js_whitespace(*c))
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(start);
    value[start..end].to_string()
}

/// JS `\b`: a boundary between `[A-Za-z0-9_]` and anything else. Rust's `\b` is Unicode aware,
/// which matters next to CJK text, so it is emulated with lookarounds.
const JS_WORD_BOUNDARY: &str =
    "(?:(?<=[A-Za-z0-9_])(?![A-Za-z0-9_])|(?<![A-Za-z0-9_])(?=[A-Za-z0-9_]))";

/// JS `\s`: WhiteSpace or LineTerminator, which differs from Rust's `\p{White_Space}`.
const JS_WS_CHARS: &str = "\\u0009-\\u000d\\u0020\\u0085\\u00a0\\u01680\\u0180e\\u02000-\\u0200a\\u02028\\u02029\\u0202f\\u0205f\\u03000\\ufeff";
const JS_WS: &str = "[\\u0009-\\u000d\\u0020\\u0085\\u00a0\\u01680\\u0180e\\u02000-\\u0200a\\u02028\\u02029\\u0202f\\u0205f\\u03000\\ufeff]";
/// The same set without the brackets, for use inside a character class.
const JS_WS_INNER: &str = JS_WS_CHARS;

/// JS `.`: anything but a line terminator. Rust's `.` only excludes `\n`.
const JS_DOT: &str = "[^\\u00000a\\u00000d\\u002028\\u002029]";

/// Rewrites a JS pattern source into the same pattern for the Rust regex engine.
fn translate_js_pattern(source: &str) -> String {
    let mut out = String::new();
    let mut in_class = false;
    let mut chars = source.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            let Some(escaped) = chars.next() else {
                out.push('\\');
                break;
            };
            match escaped {
                'b' if !in_class => out.push_str(JS_WORD_BOUNDARY),
                's' => out.push_str(if in_class { JS_WS_INNER } else { JS_WS }),
                'd' => out.push_str(if in_class { "0-9" } else { "[0-9]" }),
                'w' => out.push_str(if in_class {
                    "A-Za-z0-9_"
                } else {
                    "[A-Za-z0-9_]"
                }),
                _ => {
                    out.push('\\');
                    out.push(escaped);
                }
            }
        } else if c == '[' && !in_class {
            in_class = true;
            out.push('[');
        } else if c == ']' && in_class {
            in_class = false;
            out.push(']');
        } else if c == '.' && !in_class {
            out.push_str(JS_DOT);
        } else {
            out.push(c);
        }
    }
    out
}

/// One regex per set. The source tests each pattern in turn and only `is_match` is ever read,
/// so an alternation answers the same question in one pass. Each branch is compiled alone
/// first, so an error still names the pattern that failed.
fn build_pattern_set(patterns: &[&'static str]) -> Result<Regex, String> {
    let mut alternation = String::new();
    for pattern in patterns {
        let translated = translate_js_pattern(pattern);
        Regex::new(&format!("(?i){translated}"))
            .map_err(|error| format!("invalid pattern {pattern}: {error}"))?;
        if !alternation.is_empty() {
            alternation.push('|');
        }
        alternation.push_str("(?:");
        alternation.push_str(&translated);
        alternation.push(')');
    }
    Regex::new(&format!("(?i)(?:{alternation})"))
        .map_err(|error| format!("invalid pattern set: {error}"))
}

fn login_patterns() -> Result<&'static Regex, String> {
    static PATTERNS: OnceLock<Result<Regex, String>> = OnceLock::new();
    match PATTERNS
        .get_or_init(|| {
            build_pattern_set(&[
                "\\blogin\\b",
                "\\bsign[\\s-]?in\\b",
                "\\bsigned out\\b",
                "\\bsession expired\\b",
                "欢迎使用\\s*Tabbit\\s*浏览器",
                "免费使用最全最先进的模型",
            ])
        })
        .as_ref()
    {
        Ok(patterns) => Ok(patterns),
        Err(error) => Err(error.clone()),
    }
}

fn invalid_request_patterns() -> Result<&'static Regex, String> {
    static PATTERNS: OnceLock<Result<Regex, String>> = OnceLock::new();
    match PATTERNS
        .get_or_init(|| {
            build_pattern_set(&[
                "\\binvalid[_\\s-]?request\\b",
                "\\bbad request\\b",
                "\\bmalformed\\b",
                "\\bunsupported\\b",
                "\\bmissing required\\b",
                "\\brequired field\\b",
                "\\bprompt is required\\b",
                "\\binput is required\\b",
                "\\bcontext length\\b",
                "\\btoken limit\\b",
                "\\btoo many input tokens\\b",
            ])
        })
        .as_ref()
    {
        Ok(patterns) => Ok(patterns),
        Err(error) => Err(error.clone()),
    }
}

fn retryable_availability_patterns() -> Result<&'static Regex, String> {
    static PATTERNS: OnceLock<Result<Regex, String>> = OnceLock::new();
    match PATTERNS
        .get_or_init(|| {
            build_pattern_set(&[
                "\\[492\\]",
                "\\b429\\b",
                "\\b5\\d{2}\\b",
                "\\brate limit\\b",
                "\\bquota\\b",
                "\\binsufficient\\b",
                "\\bcredit\\b",
                "\\bbilling\\b",
                "\\bexhausted\\b",
                "\\boverload(?:ed)?\\b",
                "\\bbusy\\b",
                "\\bcapacity\\b",
                "\\bservice unavailable\\b",
                "\\btemporarily unavailable\\b",
                "\\bserver error\\b",
                "\\bbad gateway\\b",
                "\\bgateway timeout\\b",
                "\\btimeout\\b",
                "\\btimed out\\b",
                "\\bnetwork\\b",
                "\\bconnection\\b",
                "\\bsocket\\b",
                "\\beconn",
                "\\betimedout\\b",
                "\\benotfound\\b",
                "\\bmodel not found\\b",
                "\\bdoes not exist\\b",
                "\\bnot found\\b",
                "\\bunavailable\\b",
                "\\bupgrade\\b",
                "\\bpremium\\b",
                "\\bsubscription\\b",
                "\\bpermission\\b",
                "\\bforbidden\\b",
                "\\bnot authorized\\b",
                "\\baccess denied\\b",
                "Service is busy\\.?\\s*Please try again tomorrow\\.?",
                "AI\\s*服务.*不可用",
                "暂时不可用",
                "稍后重试",
                "欢迎使用\\s*Tabbit\\s*浏览器",
                "免费使用最全最先进的模型",
            ])
        })
        .as_ref()
    {
        Ok(patterns) => Ok(patterns),
        Err(error) => Err(error.clone()),
    }
}

const RETRYABLE_TRANSPORT_ERRORS: [&str; 6] = [
    "timeout",
    "send_failed",
    "send_threw",
    "stopGenerating_without_text",
    "chatFinished_without_text",
    "model_unavailable",
];

struct PriorityRoute {
    display_name: &'static str,
    tier: &'static str,
    order: usize,
}

const PRIORITY_ROUTE: [PriorityRoute; 7] = [
    PriorityRoute {
        display_name: "Claude-Opus-4.7",
        tier: "primary",
        order: 1,
    },
    PriorityRoute {
        display_name: "GPT-5.5",
        tier: "primary",
        order: 2,
    },
    PriorityRoute {
        display_name: "Claude-Sonnet-4.6",
        tier: "primary",
        order: 3,
    },
    PriorityRoute {
        display_name: "GPT-5.4",
        tier: "primary",
        order: 4,
    },
    PriorityRoute {
        display_name: "DeepSeek-V4-Pro",
        tier: "backup",
        order: 5,
    },
    PriorityRoute {
        display_name: "GLM-5.1",
        tier: "backup",
        order: 6,
    },
    PriorityRoute {
        display_name: "Gemini-3.1-Pro",
        tier: "backup",
        order: 7,
    },
];

fn preferred_route_for_name(name: &str) -> Option<&'static PriorityRoute> {
    // `name.toLowerCase()` against `route.displayName.toLowerCase()`; both sides are ASCII.
    PRIORITY_ROUTE
        .iter()
        .find(|route| route.display_name.eq_ignore_ascii_case(name))
}

// ---- JS value semantics -----------------------------------------------------------------------

fn is_undefined(value: &Value) -> bool {
    js::is_undefined(value)
}

fn js_falsy(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Bool(b) => !*b,
        Value::Number(n) => match n.as_f64() {
            Some(x) => x == 0.0 || x.is_nan(),
            None => true,
        },
        Value::String(s) => s.is_empty(),
        Value::Object(o) if o.len() == 1 => match o.keys().next().map(|k| k.as_str()) {
            Some("$undefined") => true,
            Some("$num") => o
                .get("$num")
                .and_then(|v| v.as_str())
                .is_some_and(|s| s == "NaN"),
            _ => false,
        },
        _ => false,
    }
}

fn js_truthy(value: &Value) -> bool {
    !js_falsy(value)
}

/// A JS string from a structured value, `{"$utf16": [...]}` included.
fn as_js_string(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Object(_) if js::string_units(value).is_some() => {
            js::string_units(value).map(|units| String::from_utf16_lossy(&units))
        }
        _ => None,
    }
}

fn clean_text(value: &Value) -> String {
    match as_js_string(value) {
        Some(text) => js_trim(&text),
        None => String::new(),
    }
}

fn optional_prop(value: &Value, name: &str) -> Option<Value> {
    match value {
        Value::Object(o) => o.get(name).cloned(),
        _ => None,
    }
}

/// `value.name` where a null or undefined receiver throws, as JS does.
fn get_prop(value: &Value, name: &str) -> Result<Option<Value>, String> {
    match value {
        Value::Object(o) => Ok(o.get(name).cloned()),
        Value::Null => Err(format!(
            "TypeError: Cannot read properties of null (reading '{name}')"
        )),
        v if is_undefined(v) => Err(format!(
            "TypeError: Cannot read properties of undefined (reading '{name}')"
        )),
        _ => Ok(None),
    }
}

/// `value.name` through optional chaining (`value?.name`): never throws, absent reads as undefined.
fn optional_prop_or_null(value: &Value, name: &str) -> Value {
    optional_prop(value, name).unwrap_or_else(|| Value::Null)
}

/// JS `String(value)`, the template-literal coercion.
fn js_to_string(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Null => "null".into(),
        Value::Bool(b) => if *b { "true" } else { "false" }.into(),
        Value::Number(n) => js::number_to_string(n.as_f64().unwrap_or(0.0)),
        Value::Array(items) => items
            .iter()
            .map(|item| match item {
                Value::Null => String::new(),
                v if is_undefined(v) => String::new(),
                _ => js_to_string(item),
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(o) => {
            let marker = o.keys().next().filter(|_| o.len() == 1).map(|k| k.as_str());
            match marker {
                Some("$undefined") => "undefined".into(),
                Some("$num") => number_marker(o.get("$num")),
                Some("$utf16") => as_js_string(value).unwrap_or_default(),
                Some("$bigint") => o
                    .get("$bigint")
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string())
                    .unwrap_or_default(),
                Some("$map") => "[object Map]".into(),
                Some("$set") => "[object Set]".into(),
                Some("$bytes") => o
                    .get("$bytes")
                    .and_then(|v| v.as_array())
                    .map(|bytes| {
                        bytes
                            .iter()
                            .map(|b| b.as_u64().unwrap_or(0).to_string())
                            .collect::<Vec<_>>()
                            .join(",")
                    })
                    .unwrap_or_default(),
                Some("$buffer") => o
                    .get("$buffer")
                    .and_then(|v| v.as_array())
                    .map(|bytes| {
                        let raw: Vec<u8> = bytes
                            .iter()
                            .filter_map(|b| b.as_u64().and_then(|n| u8::try_from(n).ok()))
                            .collect();
                        String::from_utf8_lossy(&raw).into_owned()
                    })
                    .unwrap_or_default(),
                Some("$date") => o
                    .get("$date")
                    .and_then(|v| v.as_str())
                    .map(|s| {
                        if s == "Invalid" {
                            "Invalid Date".into()
                        } else {
                            s.to_string()
                        }
                    })
                    .unwrap_or_default(),
                Some("$regexp") => o
                    .get("$regexp")
                    .and_then(|v| v.as_object())
                    .map(|inner| {
                        format!(
                            "/{}/{}",
                            inner.get("source").and_then(|v| v.as_str()).unwrap_or(""),
                            inner.get("flags").and_then(|v| v.as_str()).unwrap_or("")
                        )
                    })
                    .unwrap_or_default(),
                Some("$object") => "[object Object]".into(),
                _ => "[object Object]".into(),
            }
        }
    }
}

fn number_marker(value: Option<&Value>) -> String {
    let Some(text) = value.and_then(|v| v.as_str()) else {
        return String::new();
    };
    match text {
        "NaN" => "NaN".into(),
        "Infinity" => "Infinity".into(),
        "-Infinity" => "-Infinity".into(),
        "-0" => "0".into(),
        _ => text.to_string(),
    }
}

/// `Buffer.from(text, "latin1").toString("utf8")`: each code unit becomes one byte, then the
/// bytes decode as UTF-8 with U+FFFD for the invalid parts, skipping only the maximal valid
/// subsequence each time.
fn latin1_to_utf8(text: &str) -> String {
    let bytes: Vec<u8> = text.chars().map(|c| (c as u32 & 0xFF) as u8).collect();
    let mut out = String::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let lead = bytes[i];
        if lead < 0x80 {
            out.push(char::from(lead));
            i += 1;
            continue;
        }
        let (length, first_lower, first_upper) = match lead {
            0xc0..=0xc1 => (1, 0, 0),
            0xc2..=0xdf => (2, 0x80, 0xbf),
            0xe0 => (3, 0xa0, 0xbf),
            0xe1..=0xec => (3, 0x80, 0xbf),
            0xed => (3, 0x80, 0x9f),
            0xf0 => (4, 0x90, 0xbf),
            0xf1..=0xf3 => (4, 0x80, 0xbf),
            0xf4 => (4, 0x80, 0x8f),
            _ => (1, 0, 0),
        };
        if length == 1 {
            out.push('\u{FFFD}');
            i += 1;
            continue;
        }
        let mut continuations = 0;
        while continuations < length - 1 && i + continuations + 1 < bytes.len() {
            let next = bytes[i + continuations + 1];
            if !(0x80..=0xbf).contains(&next) {
                break;
            }
            continuations += 1;
        }
        if continuations == 0 || bytes[i + 1] < first_lower || bytes[i + 1] > first_upper {
            out.push('\u{FFFD}');
            i += 1;
            continue;
        }
        if continuations < length - 1 {
            out.push('\u{FFFD}');
            i += continuations + 1;
            continue;
        }
        let code = match length {
            2 => ((lead as u32 & 0x1f) << 6) | (bytes[i + 1] as u32 & 0x3f),
            3 => {
                ((lead as u32 & 0x0f) << 12)
                    | ((bytes[i + 1] as u32 & 0x3f) << 6)
                    | (bytes[i + 2] as u32 & 0x3f)
            }
            _ => {
                ((lead as u32 & 0x07) << 18)
                    | ((bytes[i + 1] as u32 & 0x3f) << 12)
                    | ((bytes[i + 2] as u32 & 0x3f) << 6)
                    | (bytes[i + 3] as u32 & 0x3f)
            }
        };
        match char::from_u32(code) {
            Some(c) => out.push(c),
            None => out.push('\u{FFFD}'),
        }
        i += length;
    }
    out
}

fn decode_latin1_utf8(value: &Value) -> String {
    let text = clean_text(value);
    if text.is_empty() {
        return String::new();
    }
    let decoded = js_trim(&latin1_to_utf8(&text));
    if !decoded.is_empty() && !decoded.contains('\u{FFFD}') {
        decoded
    } else {
        text
    }
}

fn strip_tabbit_prefix(value: &str) -> String {
    let prefix: String = value
        .chars()
        .take(TABBIT_ID_PREFIX.chars().count())
        .collect();
    if prefix.eq_ignore_ascii_case(TABBIT_ID_PREFIX) {
        value.chars().skip(7).collect()
    } else {
        value.to_string()
    }
}

// ---- the ported functions ---------------------------------------------------------------------

fn allowed_model_names() -> Option<Vec<String>> {
    let raw = std::env::var("TABBIT_ALLOWED_MODELS")
        .map(|value| js_trim(&value))
        .unwrap_or_default();
    let source = if raw.is_empty() {
        DEFAULT_ALLOWED_MODELS.join(",")
    } else {
        raw
    };
    if source == "*" {
        return None;
    }

    let mut names: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for entry in source.split(',') {
        let name = strip_tabbit_prefix(&js_trim(entry));
        if name.is_empty() || seen.contains(&name.to_lowercase()) {
            continue;
        }
        seen.insert(name.to_lowercase());
        names.push(name);
    }
    if names.is_empty() {
        return Some(
            DEFAULT_ALLOWED_MODELS
                .iter()
                .map(|s| s.to_string())
                .collect(),
        );
    }
    Some(names)
}

fn gateway_model_allowed(model_id: &Value) -> bool {
    let names = allowed_model_names();
    let Some(names) = &names else {
        return true;
    };

    let suffix = strip_tabbit_prefix(&clean_text(model_id)).to_lowercase();
    if suffix.is_empty() || suffix == "priority" {
        return true;
    }

    names.iter().any(|name| name.to_lowercase() == suffix)
}

/// Port of `isGatewayModelAllowed` (`src/tabbit-bridge-core.js:31`).
pub fn is_gateway_model_allowed(model_id: Value) -> Result<Value, String> {
    Ok(Value::Bool(gateway_model_allowed(&model_id)))
}

/// Port of `filterAllowedGatewayModels` (`src/tabbit-bridge-core.js:45`).
pub fn filter_allowed_gateway_models(models: Value) -> Result<Value, String> {
    let names = allowed_model_names();
    let Some(_names) = &names else {
        return Ok(models);
    };

    let Some(array) = models.as_array() else {
        return Err(match &models {
            Value::Null => "TypeError: Cannot read properties of null (reading 'filter')".into(),
            v if is_undefined(v) => {
                "TypeError: Cannot read properties of undefined (reading 'filter')".into()
            }
            _ => "TypeError: models.filter is not a function".into(),
        });
    };

    let mut kept: Vec<Value> = Vec::new();
    for model in array {
        let id = match model {
            Value::Null => {
                return Err("TypeError: Cannot read properties of null (reading 'id')".into());
            }
            v if is_undefined(v) => {
                return Err("TypeError: Cannot read properties of undefined (reading 'id')".into());
            }
            _ => optional_prop(model, "id").unwrap_or(Value::Null),
        };
        let keep = id
            .as_str()
            .is_some_and(|value| value == priority_model_alias())
            || gateway_model_allowed(&id);
        if keep {
            kept.push(model.clone());
        }
    }
    Ok(Value::Array(kept))
}

/// Port of `normalizeRequestedModelId` (`src/tabbit-bridge-core.js:205`).
pub fn normalize_requested_model_id(requested_model: Value) -> Result<Value, String> {
    let trimmed = clean_text(&requested_model);
    if trimmed.is_empty() {
        return Ok(Value::String(priority_model_alias().to_string()));
    }

    let lowered = trimmed.to_lowercase();
    if lowered == priority_model_alias() || lowered == "priority" {
        return Ok(Value::String(priority_model_alias().to_string()));
    }

    if lowered.starts_with(TABBIT_ID_PREFIX) {
        let suffix = trimmed
            .chars()
            .skip(TABBIT_ID_PREFIX.chars().count())
            .collect::<String>();
        if let Some(route) = preferred_route_for_name(&suffix) {
            return Ok(Value::String(route_gateway_id(route)));
        }
        if suffix.to_lowercase() == "default" {
            return Ok(Value::String(format!("{TABBIT_ID_PREFIX}Default")));
        }
        return Ok(Value::String(format!("{TABBIT_ID_PREFIX}{suffix}")));
    }

    if let Some(route) = preferred_route_for_name(&trimmed) {
        return Ok(Value::String(route_gateway_id(route)));
    }

    if lowered == "default" {
        return Ok(Value::String(format!("{TABBIT_ID_PREFIX}Default")));
    }

    Ok(Value::String(format!("{TABBIT_ID_PREFIX}{trimmed}")))
}

/// Port of `toGatewayModelId` (`src/tabbit-bridge-core.js:242`).
pub fn to_gateway_model_id(display_name: Value) -> Result<Value, String> {
    Ok(Value::String(format!(
        "{TABBIT_ID_PREFIX}{}",
        js_to_string(&display_name)
    )))
}

fn virtual_priority_descriptor() -> Value {
    object(vec![
        ("id", Value::String(priority_model_alias().to_string())),
        ("displayName", Value::String("priority".into())),
        ("selectedModel", Value::Null),
        ("tabbit_display_name", Value::String("priority".into())),
        ("supports_images", Value::Bool(true)),
        ("supports_tools", Value::Bool(true)),
        ("support_thinking", Value::Bool(true)),
        (
            "model_access_type",
            Value::String("virtual_priority".into()),
        ),
        ("available_in_tabbit_catalog", Value::Bool(true)),
        ("source", Value::String("virtual".into())),
        ("priority_group", Value::String("virtual".into())),
        ("priority_rank", Value::Number(0.into())),
    ])
}

fn static_route_descriptor(route: &PriorityRoute, catalog_match: Option<&Value>) -> Value {
    let pick = |name: &str, fallback: Value| -> Value {
        match catalog_match.and_then(|m| optional_prop(m, name)) {
            Some(value) if !value.is_null() && !is_undefined(&value) => value,
            _ => fallback,
        }
    };
    let or_text = |name: &str, fallback: &str| -> Value {
        match catalog_match.and_then(|m| optional_prop(m, name)) {
            Some(value) if js_truthy(&value) => value,
            _ => Value::String(fallback.to_string()),
        }
    };
    let or_null = |name: &str| -> Value {
        match catalog_match.and_then(|m| optional_prop(m, name)) {
            Some(value) if js_truthy(&value) => value,
            _ => Value::Null,
        }
    };

    let supports_images = pick(
        "supports_images",
        Value::Bool(route.tier == "primary" || route.display_name == "Gemini-3.1-Pro"),
    );
    let supports_tools = pick("supports_tools", Value::Bool(true));
    let support_thinking = pick(
        "support_thinking",
        Value::Bool(route.display_name != "GPT-5.5"),
    );

    object(vec![
        ("id", Value::String(route_gateway_id(route))),
        ("displayName", Value::String(route.display_name.into())),
        (
            "selectedModel",
            or_text("selectedModel", route.display_name),
        ),
        (
            "tabbit_display_name",
            or_text("tabbit_display_name", route.display_name),
        ),
        ("supports_images", supports_images),
        ("supports_tools", supports_tools),
        ("support_thinking", support_thinking),
        ("model_access_type", or_null("model_access_type")),
        (
            "available_in_tabbit_catalog",
            Value::Bool(catalog_match.is_some()),
        ),
        ("source", Value::String("priority_route".into())),
        ("priority_group", Value::String(route.tier.into())),
        ("priority_rank", Value::Number((route.order as i64).into())),
    ])
}

fn model_descriptor_from_catalog_model(model: &Value, index: usize) -> Value {
    let raw = optional_prop_or_null(model, "display_name");
    let raw_text = clean_text(&raw);
    let decoded = decode_latin1_utf8(&raw);

    let route = preferred_route_for_name(&decoded).or_else(|| preferred_route_for_name(&raw_text));
    if let Some(route) = route {
        return catalog_descriptor(model, route.display_name, &raw_text);
    }

    if is_likely_default_model(model, index, &decoded) {
        return catalog_descriptor(model, "Default", &raw_text);
    }

    let display_name: &str = if !decoded.is_empty() {
        &decoded
    } else {
        &raw_text
    };
    catalog_descriptor(model, display_name, &raw_text)
}

/// `raw_text` arrives from the caller, which already cleaned it once.
fn catalog_descriptor(model: &Value, display_name: &str, raw_text: &str) -> Value {
    let selected = if !raw_text.is_empty() {
        raw_text.to_string()
    } else {
        display_name.to_string()
    };

    object(vec![
        (
            "id",
            Value::String(format!("{TABBIT_ID_PREFIX}{display_name}")),
        ),
        ("displayName", Value::String(display_name.into())),
        ("selectedModel", Value::String(selected.clone())),
        ("tabbit_display_name", Value::String(selected)),
        ("supports_images", bool_prop(model, "supports_images")),
        ("supports_tools", bool_prop(model, "supports_tools")),
        ("support_thinking", bool_prop(model, "support_thinking")),
        (
            "model_access_type",
            truthy_prop_or_null(model, "model_access_type"),
        ),
        ("available_in_tabbit_catalog", Value::Bool(true)),
        ("source", Value::String("tabbit".into())),
        ("priority_group", Value::Null),
        ("priority_rank", Value::Null),
    ])
}

fn bool_prop(model: &Value, name: &str) -> Value {
    Value::Bool(js_truthy(&optional_prop_or_null(model, name)))
}

fn truthy_prop_or_null(model: &Value, name: &str) -> Value {
    let value = optional_prop_or_null(model, name);
    if js_truthy(&value) {
        value
    } else {
        Value::Null
    }
}

fn is_likely_default_model(model: &Value, index: usize, decoded_display_name: &str) -> bool {
    if js_trim(clean_text_str(decoded_display_name)).to_lowercase() == "default" {
        return true;
    }

    let access = optional_prop(model, "model_access_type");
    index == 0
        && js_truthy(model)
        && access
            .as_ref()
            .is_some_and(|v| v.is_string() && v.as_str() == Some("free_unlimited"))
        && preferred_route_for_name(decoded_display_name).is_none()
}

fn clean_text_str(text: &str) -> &str {
    text
}

/// Port of `buildGatewayCatalogBundle` (`src/tabbit-bridge-core.js:302`).
pub fn build_gateway_catalog_bundle(raw_models: Value) -> Result<Value, String> {
    let Some(array) = raw_models.as_array() else {
        return Err(match &raw_models {
            Value::Null => "TypeError: Cannot read properties of null (reading 'map')".into(),
            v if is_undefined(v) => {
                "TypeError: Cannot read properties of undefined (reading 'map')".into()
            }
            _ => "TypeError: rawModels.map is not a function".into(),
        });
    };

    let mut catalog_models: Vec<Value> = Vec::with_capacity(array.len());
    // Positions, not copies: a catalog model is cloned once into `models` and never again here.
    let mut catalog_by_id: HashMap<String, usize> = HashMap::with_capacity(array.len());
    for (index, model) in array.iter().enumerate() {
        let descriptor = model_descriptor_from_catalog_model(model, index);
        let id = optional_prop(&descriptor, "id")
            .and_then(|v| as_js_string(&v))
            .unwrap_or_default();
        catalog_by_id.insert(id, catalog_models.len());
        catalog_models.push(descriptor);
    }

    let mut seen_ids: HashSet<String> = HashSet::with_capacity(array.len() + PRIORITY_ROUTE.len());
    let mut models: Vec<Value> =
        Vec::with_capacity(catalog_models.len() + PRIORITY_ROUTE.len() + 1);
    let mut ids: Vec<String> = Vec::with_capacity(models.capacity());
    let mut push_model = |id: String, model: Value| {
        if seen_ids.insert(id.clone()) {
            ids.push(id);
            models.push(model);
        }
    };

    // The virtual and route ids are known constants, so no property read is needed for them.
    push_model(
        PRIORITY_MODEL_ALIAS.to_string(),
        virtual_priority_descriptor(),
    );
    for route in &PRIORITY_ROUTE {
        let gateway_id = route_gateway_id(route);
        let catalog_match = catalog_by_id
            .get(&gateway_id)
            .map(|index| &catalog_models[*index]);
        push_model(gateway_id, static_route_descriptor(route, catalog_match));
    }
    for model in &catalog_models {
        let id = optional_prop(model, "id")
            .and_then(|v| as_js_string(&v))
            .unwrap_or_default();
        push_model(id, model.clone());
    }

    let by_id: Vec<(String, Value)> = ids
        .iter()
        .zip(models.iter())
        .map(|(id, model)| (id.clone(), model.clone()))
        .collect();
    let by_display_name: Vec<(String, Value)> = models
        .iter()
        .map(|model| {
            let name = optional_prop(model, "displayName")
                .and_then(|v| as_js_string(&v))
                .unwrap_or_default();
            (name.to_lowercase(), model.clone())
        })
        .collect();
    let by_selected_model: Vec<(String, Value)> = models
        .iter()
        .filter(|model| optional_prop(model, "selectedModel").is_some_and(|v| js_truthy(&v)))
        .map(|model| {
            let name = optional_prop(model, "selectedModel")
                .and_then(|v| as_js_string(&v))
                .unwrap_or_default();
            (name.to_lowercase(), model.clone())
        })
        .collect();

    Ok(object(vec![
        ("models", Value::Array(models)),
        ("catalogModels", Value::Array(catalog_models)),
        ("byId", map_marker(by_id)),
        ("byDisplayName", map_marker(by_display_name)),
        ("bySelectedModel", map_marker(by_selected_model)),
        ("catalogAvailable", Value::Bool(!array.is_empty())),
    ]))
}

fn route_attempt(model: &Value, priority_group: &str, priority_rank: i64) -> Value {
    let display_name = optional_prop(model, "displayName").unwrap_or_else(js::undefined);
    let selected_model = optional_prop(model, "selectedModel").unwrap_or_else(js::undefined);
    let selected = if js_falsy(&selected_model) {
        display_name.clone()
    } else {
        selected_model
    };
    object(vec![
        (
            "gatewayModelId",
            optional_prop(model, "id").unwrap_or_else(js::undefined),
        ),
        ("displayName", display_name),
        ("selectedModel", selected),
        (
            "availableInTabbitCatalog",
            optional_prop(model, "available_in_tabbit_catalog").unwrap_or_else(js::undefined),
        ),
        ("priorityGroup", Value::String(priority_group.into())),
        ("priorityRank", Value::Number(priority_rank.into())),
    ])
}

fn policy_route_descriptor(name: &str, catalog_bundle: &Value) -> Result<Value, String> {
    let gateway_id = format!("{TABBIT_ID_PREFIX}{name}");
    let by_id = get_prop(catalog_bundle, "byId")?;
    let catalog_model = map_get(by_id.as_ref(), "byId", &Value::String(gateway_id.clone()))?;
    if let Some(model) = catalog_model {
        return Ok(model);
    }

    if let Some(route) = preferred_route_for_name(name) {
        let by_selected_model = get_prop(catalog_bundle, "bySelectedModel")?;
        let catalog_match = map_get(
            by_selected_model.as_ref(),
            "bySelectedModel",
            &Value::String(name.to_lowercase()),
        )?;
        let catalog_match = catalog_match.filter(js_truthy);
        return Ok(static_route_descriptor(route, catalog_match.as_ref()));
    }

    Ok(object(vec![
        ("id", Value::String(gateway_id)),
        ("displayName", Value::String(name.into())),
        (
            "selectedModel",
            Value::String(if name.to_lowercase() == "default" {
                "默认".into()
            } else {
                name.into()
            }),
        ),
        ("tabbit_display_name", Value::String(name.into())),
        ("supports_images", Value::Bool(true)),
        ("supports_tools", Value::Bool(true)),
        ("support_thinking", Value::Bool(false)),
        ("model_access_type", Value::Null),
        ("available_in_tabbit_catalog", Value::Bool(false)),
        ("source", Value::String("policy".into())),
        ("priority_group", Value::String("policy".into())),
        ("priority_rank", Value::Null),
    ]))
}

/// Port of `priorityRouteAttempts` (`src/tabbit-bridge-core.js:385`).
pub fn priority_route_attempts(catalog_bundle: Value) -> Result<Value, String> {
    let names = allowed_model_names();
    if let Some(names) = names {
        let mut attempts: Vec<Value> = Vec::new();
        for (index, name) in names.iter().enumerate() {
            let descriptor = policy_route_descriptor(name, &catalog_bundle)?;
            attempts.push(route_attempt(&descriptor, "policy", (index + 1) as i64));
        }
        return Ok(Value::Array(attempts));
    }

    let catalog_available = match get_prop(&catalog_bundle, "catalogAvailable")? {
        None => false,
        Some(value) => js_truthy(&value),
    };

    if !catalog_available {
        let mut attempts: Vec<Value> = Vec::new();
        for route in &PRIORITY_ROUTE {
            let by_id = get_prop(&catalog_bundle, "byId")?;
            let model = map_get(
                by_id.as_ref(),
                "byId",
                &Value::String(route_gateway_id(route)),
            )?
            .filter(js_truthy);
            let model = model.unwrap_or_else(|| static_route_descriptor(route, None));
            attempts.push(route_attempt(&model, route.tier, route.order as i64));
        }
        return Ok(Value::Array(attempts));
    }

    let mut attempts: Vec<Value> = Vec::new();
    let mut seen_ids: HashSet<String> = HashSet::new();
    fn push_attempt(
        attempts: &mut Vec<Value>,
        seen_ids: &mut HashSet<String>,
        model: Option<Value>,
        priority_group: &str,
    ) {
        let Some(model) = model else { return };
        let id = optional_prop(&model, "id")
            .and_then(|v| as_js_string(&v))
            .unwrap_or_default();
        if seen_ids.contains(&id) {
            return;
        }
        seen_ids.insert(id);
        let rank = (attempts.len() + 1) as i64;
        attempts.push(route_attempt(&model, priority_group, rank));
    }

    let by_id = get_prop(&catalog_bundle, "byId")?;
    for route in &PRIORITY_ROUTE {
        let model = map_get(
            by_id.as_ref(),
            "byId",
            &Value::String(route_gateway_id(route)),
        )?;
        if let Some(model) = model.filter(js_truthy) {
            let available =
                optional_prop(&model, "available_in_tabbit_catalog").unwrap_or(Value::Null);
            if js_truthy(&available) {
                push_attempt(&mut attempts, &mut seen_ids, Some(model), route.tier);
            }
        }
    }

    let catalog_models = match get_prop(&catalog_bundle, "catalogModels")? {
        None => Vec::new(),
        Some(value) => match value.as_array() {
            Some(array) => array.clone(),
            None => {
                return Err("TypeError: catalogBundle.catalogModels is not iterable".into());
            }
        },
    };

    for model in &catalog_models {
        let display_name = optional_prop(model, "displayName");
        let lowered = match display_name {
            Some(value) => match as_js_string(&value) {
                Some(text) => text.to_lowercase(),
                None => match &value {
                    Value::Null => {
                        return Err(
                            "TypeError: Cannot read properties of null (reading 'toLowerCase')"
                                .into(),
                        );
                    }
                    _ => return Err(
                        "TypeError: Cannot read properties of undefined (reading 'toLowerCase')"
                            .into(),
                    ),
                },
            },
            None => {
                return Err(
                    "TypeError: Cannot read properties of undefined (reading 'toLowerCase')".into(),
                );
            }
        };
        let access = clean_text(&optional_prop_or_null(model, "model_access_type"));
        if lowered != "default" && free_prefix()?.is_match(&access).unwrap_or(false) {
            push_attempt(
                &mut attempts,
                &mut seen_ids,
                Some(model.clone()),
                "catalog_free",
            );
        }
    }

    let default_model = catalog_models.iter().find(|model| {
        optional_prop(model, "displayName")
            .and_then(|v| as_js_string(&v))
            .map(|name| name.to_lowercase() == "default")
            .unwrap_or(false)
    });
    push_attempt(
        &mut attempts,
        &mut seen_ids,
        default_model.cloned(),
        "catalog_default",
    );

    if attempts.is_empty() {
        push_attempt(
            &mut attempts,
            &mut seen_ids,
            catalog_models.first().cloned(),
            "catalog_fallback",
        );
    }

    Ok(Value::Array(attempts))
}

fn free_prefix() -> Result<&'static Regex, String> {
    static PATTERN: OnceLock<Result<Regex, String>> = OnceLock::new();
    match PATTERN.get_or_init(|| {
        Regex::new(r"(?i)^free(?:_|$)").map_err(|error| format!("free prefix: {error}"))
    }) {
        Ok(pattern) => Ok(pattern),
        Err(error) => Err(error.clone()),
    }
}

/// Port of `classifyAttemptFailure` (`src/tabbit-bridge-core.js:526`).
pub fn classify_attempt_failure(result: Value) -> Result<Value, String> {
    let ok = match get_prop(&result, "ok")? {
        None => false,
        Some(value) => js_truthy(&value),
    };
    if ok {
        return Ok(object(vec![
            ("retryable", Value::Bool(false)),
            ("reason", Value::String("success".into())),
        ]));
    }

    let error = clean_text(&optional_prop_or_null(&result, "error"));
    let detail = clean_text(&optional_prop_or_null(&result, "detail"));

    if error == "login_required" {
        return Ok(classification(false, "login_required"));
    }
    if error == "invalid_request" {
        return Ok(classification(false, "invalid_request"));
    }
    if error == "model_unavailable" {
        return Ok(classification(true, "upstream_unavailable"));
    }
    if RETRYABLE_TRANSPORT_ERRORS.contains(&error.as_str()) {
        return Ok(classification(true, &error));
    }
    if matches_any(&detail, login_patterns()?) {
        return Ok(classification(false, "login_required"));
    }
    if matches_any(&detail, invalid_request_patterns()?) {
        return Ok(classification(false, "invalid_request"));
    }
    if matches_any(&detail, retryable_availability_patterns()?) {
        return Ok(classification(true, "upstream_unavailable"));
    }

    let reason = if error.is_empty() {
        "tabbit_error"
    } else {
        error.as_str()
    };
    Ok(classification(false, reason))
}

fn classification(retryable: bool, reason: &str) -> Value {
    object(vec![
        ("retryable", Value::Bool(retryable)),
        ("reason", Value::String(reason.into())),
    ])
}

fn matches_any(text: &str, pattern: &Regex) -> bool {
    pattern.is_match(text).unwrap_or(false)
}

// ---- structured-value helpers ------------------------------------------------------------------

fn object(entries: Vec<(&str, Value)>) -> Value {
    Value::Object(
        entries
            .into_iter()
            .map(|(key, value)| (key.to_string(), value))
            .collect(),
    )
}

fn map_marker(entries: Vec<(String, Value)>) -> Value {
    let pairs: Vec<Vec<Value>> = entries
        .into_iter()
        .map(|(key, value)| vec![Value::String(key), value])
        .collect();
    serde_json::json!({ "$map": pairs })
}

/// A `Map` entry lookup: the receiver must be a `$map` marker, as JS `map.get(key)` requires a Map.
fn map_get(receiver: Option<&Value>, name: &str, key: &Value) -> Result<Option<Value>, String> {
    let Some(receiver) = receiver else {
        return Err("TypeError: Cannot read properties of undefined (reading 'get')".into());
    };
    match receiver {
        Value::Null => Err("TypeError: Cannot read properties of null (reading 'get')".into()),
        Value::Object(o) if o.len() == 1 && o.get("$map").is_some() => {
            let entries = o.get("$map").and_then(|v| v.as_array());
            let Some(entries) = entries else {
                return Err(format!("TypeError: {name}.get is not a function"));
            };
            Ok(entries
                .iter()
                .find(|entry| {
                    entry
                        .as_array()
                        .is_some_and(|pair| pair.len() == 2 && same_string(&pair[0], key))
                })
                .and_then(|entry| entry.as_array().map(|pair| pair[1].clone()))
                .filter(|value| !is_undefined(value)))
        }
        _ => Err(format!("TypeError: {name}.get is not a function")),
    }
}

fn same_string(left: &Value, right: &Value) -> bool {
    match (as_js_string(left), as_js_string(right)) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}
