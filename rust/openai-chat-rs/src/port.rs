//! The Rust port of `src/openai-chat.js`.
//!
//! Every exported function reproduces the JavaScript exactly: same key order, same error
//! text, same error class. Values JSON cannot express travel as single-key markers
//! (`{"$undefined":true}`, `{"$utf16":[...]}`, `{"$num":"NaN"}`) which this file reads and
//! emits verbatim; `index.cjs` revives them.

#![forbid(unsafe_code)]

mod pinned;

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

/// JavaScript `v ?? fallback`.
fn nullish_or(v: &Value, fallback: Value) -> Value {
    if js::is_undefined(v) || v.is_null() {
        fallback
    } else {
        v.clone()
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
    match v {
        Value::String(_) | Value::Object(_) if js::string_units(v).is_some() => {
            trim_units(&js::string_units(v).unwrap_or_default())
        }
        _ => Vec::new(),
    }
}

fn clean_text_value(v: &Value) -> Value {
    let units = clean_text(v);
    js::utf16_string(&units)
}

/// JavaScript `Number(v)`.
fn js_number(v: &Value) -> f64 {
    match v {
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::Bool(b) => {
            if *b {
                1.0
            } else {
                0.0
            }
        }
        Value::Null => 0.0,
        Value::String(_) => {
            js_number_from_units(&trim_units(&js::string_units(v).unwrap_or_default()))
        }
        Value::Array(items) => {
            if items.is_empty() {
                0.0
            } else if items.len() == 1 {
                js_number(&items[0])
            } else {
                f64::NAN
            }
        }
        Value::Object(_) => {
            if js::is_undefined(v) {
                f64::NAN
            } else {
                js::as_number(v).unwrap_or(f64::NAN)
            }
        }
    }
}

/// JavaScript `Number(string)`, trimmed, blank is 0.
fn js_number_from_units(units: &[u16]) -> f64 {
    let text = units_to_string(units);
    if text.is_empty() {
        return 0.0;
    }
    match text.as_str() {
        "Infinity" | "+Infinity" => return f64::INFINITY,
        "-Infinity" => return f64::NEG_INFINITY,
        "NaN" => return f64::NAN,
        _ => {}
    }
    let lower = text.to_lowercase();
    for (prefix, radix) in [("0x", 16u32), ("0b", 2), ("0o", 8)] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            if rest.is_empty() {
                return f64::NAN;
            }
            let cleaned = strip_separators(rest);
            let mut value = 0f64;
            for c in cleaned.chars() {
                let digit = match radix {
                    16 => c.to_digit(16),
                    2 => c.to_digit(2),
                    _ => c.to_digit(8),
                };
                match digit {
                    Some(d) => value = value * f64::from(radix) + f64::from(d),
                    None => return f64::NAN,
                }
            }
            return value;
        }
    }
    let cleaned = strip_separators(&text);
    if js_decimal_shape(&cleaned) {
        cleaned.parse::<f64>().unwrap_or(f64::NAN)
    } else {
        f64::NAN
    }
}

/// JavaScript numeric separators: a `_` sitting between two digits is ignored.
fn strip_separators(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(chars.len());
    for (i, c) in chars.iter().enumerate() {
        if *c == '_'
            && i > 0
            && i + 1 < chars.len()
            && chars[i - 1].is_ascii_digit()
            && chars[i + 1].is_ascii_digit()
        {
            continue;
        }
        out.push(*c);
    }
    out
}

/// Whether `text` is one JavaScript decimal literal.
fn js_decimal_shape(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    let mut int_digits = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
        int_digits += 1;
    }
    let mut frac_digits = 0;
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
            frac_digits += 1;
        }
    }
    if int_digits == 0 && frac_digits == 0 {
        return false;
    }
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        i += 1;
        if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        let mut exp_digits = 0;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
            exp_digits += 1;
        }
        if exp_digits == 0 {
            return false;
        }
    }
    i == bytes.len()
}

fn random_uuid() -> String {
    let mut bytes = [0u8; 16];
    for byte in bytes.iter_mut() {
        *byte = (pinned::random() * 256.0).floor() as u8;
    }
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// JavaScript `randomId(prefix)`.
fn random_id(prefix: &str) -> String {
    format!("{prefix}_{}", random_uuid())
}

// ----------------------------------------------------------------------------------------------
// JSON.parse, as JavaScript runs it
// ----------------------------------------------------------------------------------------------

fn utf8_char(bytes: &[u8], start: usize) -> Option<(char, usize)> {
    let b0 = *bytes.get(start)?;
    if b0 < 0x80 {
        return Some((b0 as char, start + 1));
    }
    if b0 < 0xc0 {
        return None;
    }
    let width = if b0 < 0xe0 {
        2
    } else if b0 < 0xf0 {
        3
    } else {
        4
    };
    if bytes.len() < start + width {
        return None;
    }
    let mut code = (b0 & (0xffu8 >> width)) as u32;
    for i in 1..width {
        let b = bytes[start + i];
        if b & 0xc0 != 0x80 {
            return None;
        }
        code = (code << 6) | (b & 0x3f) as u32;
    }
    match char::from_u32(code) {
        Some(c) => Some((c, start + width)),
        None => Some((char::REPLACEMENT_CHARACTER, start + width)),
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn skip_ws(&mut self) {
        loop {
            match self.bytes.get(self.pos) {
                Some(b' ') | Some(b'\t') | Some(b'\n') | Some(b'\r') => self.pos += 1,
                _ => return,
            }
        }
    }

    fn value(&mut self) -> Result<Value, String> {
        match self.bytes.get(self.pos) {
            None => Err("SyntaxError: Unexpected end of JSON input".to_string()),
            Some(b'{') => self.object(),
            Some(b'[') => self.array(),
            Some(b'"') => Ok(Value::String(self.string()?)),
            Some(b't') => self.literal("true", Value::Bool(true)),
            Some(b'f') => self.literal("false", Value::Bool(false)),
            Some(b'n') => self.literal("null", Value::Null),
            Some(b'-') | Some(b'0'..=b'9') => self.number(),
            Some(_) => Err("SyntaxError: Unexpected token in JSON".to_string()),
        }
    }

    fn literal(&mut self, text: &str, value: Value) -> Result<Value, String> {
        if self.bytes[self.pos..].starts_with(text.as_bytes()) {
            self.pos += text.len();
            Ok(value)
        } else {
            Err("SyntaxError: Unexpected token in JSON".to_string())
        }
    }

    fn number(&mut self) -> Result<Value, String> {
        let start = self.pos;
        if self.bytes.get(self.pos) == Some(&b'-') {
            self.pos += 1;
        }
        let mut digits = 0;
        while matches!(self.bytes.get(self.pos), Some(b'0'..=b'9')) {
            self.pos += 1;
            digits += 1;
        }
        if digits == 0 {
            return Err("SyntaxError: Unexpected token in JSON".to_string());
        }
        if self.bytes.get(self.pos) == Some(&b'.') {
            self.pos += 1;
            let mut frac = 0;
            while matches!(self.bytes.get(self.pos), Some(b'0'..=b'9')) {
                self.pos += 1;
                frac += 1;
            }
            if frac == 0 {
                return Err("SyntaxError: Unexpected token in JSON".to_string());
            }
        }
        if matches!(self.bytes.get(self.pos), Some(b'e') | Some(b'E')) {
            self.pos += 1;
            if matches!(self.bytes.get(self.pos), Some(b'+') | Some(b'-')) {
                self.pos += 1;
            }
            let mut exp = 0;
            while matches!(self.bytes.get(self.pos), Some(b'0'..=b'9')) {
                self.pos += 1;
                exp += 1;
            }
            if exp == 0 {
                return Err("SyntaxError: Unexpected token in JSON".to_string());
            }
        }
        let text = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| "SyntaxError: Unexpected token in JSON".to_string())?;
        let x: f64 = text.parse().unwrap_or(f64::NAN);
        Ok(js::number(x))
    }

    fn hex4(&mut self) -> Result<u16, String> {
        let mut code: u32 = 0;
        for _ in 0..4 {
            let b = match self.bytes.get(self.pos) {
                Some(b) => *b,
                None => return Err("SyntaxError: Unexpected end of JSON input".to_string()),
            };
            let digit = match b {
                b'0'..=b'9' => (b - b'0') as u32,
                b'a'..=b'f' => (b - b'a' + 10) as u32,
                b'A'..=b'F' => (b - b'A' + 10) as u32,
                _ => return Err("SyntaxError: Unexpected number in JSON".to_string()),
            };
            code = code * 16 + digit;
            self.pos += 1;
        }
        Ok(code as u16)
    }

    fn string(&mut self) -> Result<String, String> {
        self.pos += 1;
        let mut out: Vec<u16> = Vec::new();
        loop {
            let b = match self.bytes.get(self.pos) {
                Some(b) => *b,
                None => return Err("SyntaxError: Unexpected end of JSON input".to_string()),
            };
            self.pos += 1;
            match b {
                b'"' => return Ok(units_to_string(&out)),
                b'\\' => {
                    let e = match self.bytes.get(self.pos) {
                        Some(b) => *b,
                        None => return Err("SyntaxError: Unexpected end of JSON input".to_string()),
                    };
                    self.pos += 1;
                    match e {
                        b'"' => out.push(0x22),
                        b'\\' => out.push(0x5c),
                        b'/' => out.push(0x2f),
                        b'b' => out.push(0x08),
                        b'f' => out.push(0x0c),
                        b'n' => out.push(0x0a),
                        b'r' => out.push(0x0d),
                        b't' => out.push(0x09),
                        b'u' => {
                            let code = self.hex4()?;
                            let mut pushed = false;
                            if (0xd800..=0xdbff).contains(&code)
                                && self.bytes.get(self.pos) == Some(&b'\\')
                                && self.bytes.get(self.pos + 1) == Some(&b'u')
                            {
                                let save = self.pos;
                                self.pos += 2;
                                match self.hex4() {
                                    Ok(low) if (0xdc00..=0xdfff).contains(&low) => {
                                        let combined = 0x10000u32
                                            + ((u32::from(code) - 0xd800) << 10)
                                            + (u32::from(low) - 0xdc00);
                                        if let Some(c) = char::from_u32(combined) {
                                            let mut buf = [0u16; 2];
                                            push_units(&mut out, c.encode_utf16(&mut buf));
                                        }
                                        pushed = true;
                                    }
                                    _ => {
                                        self.pos = save;
                                        out.push(code);
                                    }
                                }
                            }
                            if !pushed {
                                out.push(code);
                            }
                        }
                        _ => return Err("SyntaxError: Bad escaped character".to_string()),
                    }
                }
                _ => {
                    if b < 0x20 {
                        return Err(
                            "SyntaxError: Bad control character in string literal".to_string()
                        );
                    }
                    match utf8_char(self.bytes, self.pos - 1) {
                        Some((c, next)) => {
                            self.pos = next;
                            let mut buf = [0u16; 2];
                            push_units(&mut out, c.encode_utf16(&mut buf));
                        }
                        None => return Err("SyntaxError: Unexpected token in JSON".to_string()),
                    }
                }
            }
        }
    }

    fn object(&mut self) -> Result<Value, String> {
        self.pos += 1;
        let mut map = Map::new();
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&b'}') {
            self.pos += 1;
            return Ok(Value::Object(map));
        }
        loop {
            self.skip_ws();
            if self.bytes.get(self.pos) != Some(&b'"') {
                return Err("SyntaxError: Expected double-quoted property name".to_string());
            }
            let key = self.string()?;
            self.skip_ws();
            if self.bytes.get(self.pos) != Some(&b':') {
                return Err("SyntaxError: Expected ':'".to_string());
            }
            self.pos += 1;
            self.skip_ws();
            let value = self.value()?;
            map.insert(key, value);
            self.skip_ws();
            match self.bytes.get(self.pos) {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b'}') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err("SyntaxError: Expected ',' or '}'".to_string()),
            }
        }
        Ok(Value::Object(map))
    }

    fn array(&mut self) -> Result<Value, String> {
        self.pos += 1;
        let mut items: Vec<Value> = Vec::new();
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&b']') {
            self.pos += 1;
            return Ok(Value::Array(items));
        }
        loop {
            self.skip_ws();
            let value = self.value()?;
            items.push(value);
            self.skip_ws();
            match self.bytes.get(self.pos) {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b']') => {
                    self.pos += 1;
                    break;
                }
                _ => return Err("SyntaxError: Expected ',' or ']'".to_string()),
            }
        }
        Ok(Value::Array(items))
    }
}

/// JavaScript `JSON.parse`.
fn js_parse(text: &str) -> Result<Value, String> {
    let mut parser = Parser {
        bytes: text.as_bytes(),
        pos: 0,
    };
    parser.skip_ws();
    if parser.bytes.is_empty() {
        return Err("SyntaxError: Unexpected end of JSON input".to_string());
    }
    let value = parser.value()?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return Err(format!(
            "SyntaxError: Unexpected non-whitespace character after JSON at position {}",
            parser.pos
        ));
    }
    Ok(value)
}

// ----------------------------------------------------------------------------------------------
// JSON.stringify, as JavaScript runs it
// ----------------------------------------------------------------------------------------------

fn push_json_string(out: &mut Vec<u16>, units: &[u16]) {
    push_str(out, "\"");
    for &u in units {
        match u {
            0x22 => push_str(out, "\\\""),
            0x5c => push_str(out, "\\\\"),
            0x08 => push_str(out, "\\b"),
            0x09 => push_str(out, "\\t"),
            0x0a => push_str(out, "\\n"),
            0x0c => push_str(out, "\\f"),
            0x0d => push_str(out, "\\r"),
            u if u < 0x20 => {
                push_str(out, "\\u");
                push_str(out, &format!("{u:04x}"));
            }
            _ => out.push(u),
        }
    }
    push_str(out, "\"");
}

fn stringify(out: &mut Vec<u16>, v: &Value) {
    if js::is_undefined(v) {
        push_str(out, "null");
        return;
    }
    if let Some(units) = js::string_units(v) {
        push_json_string(out, &units);
        return;
    }
    if let Some(x) = js::as_number(v) {
        push_str(out, &js::number_to_string(x));
        return;
    }
    match v {
        Value::Null => push_str(out, "null"),
        Value::Bool(b) => push_str(out, if *b { "true" } else { "false" }),
        Value::Number(n) => push_str(out, &js::number_to_string(n.as_f64().unwrap_or(f64::NAN))),
        Value::String(s) => {
            let units = s.encode_utf16().collect::<Vec<u16>>();
            push_json_string(out, &units);
        }
        Value::Array(items) => {
            push_str(out, "[");
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    push_str(out, ",");
                }
                stringify(out, item);
            }
            push_str(out, "]");
        }
        Value::Object(o) => {
            if o.len() == 1 {
                if let Some(date) = o.get("$date") {
                    let units = js_to_units(date);
                    push_json_string(out, &units);
                    return;
                }
                if o.contains_key("$regexp") || o.contains_key("$map") || o.contains_key("$set") {
                    push_str(out, "{}");
                    return;
                }
            }
            push_str(out, "{");
            let mut first = true;
            for (key, value) in o {
                if js::is_undefined(value) {
                    continue;
                }
                if !first {
                    push_str(out, ",");
                }
                first = false;
                let key_units = key.encode_utf16().collect::<Vec<u16>>();
                push_json_string(out, &key_units);
                push_str(out, ":");
                stringify(out, value);
            }
            push_str(out, "}");
        }
    }
}

/// JavaScript `JSON.stringify(value)` as UTF-16 code units.
fn js_stringify(v: &Value) -> Vec<u16> {
    let mut out = Vec::new();
    stringify(&mut out, v);
    out
}

/// JavaScript `clone(value)`: `value == null ? value : JSON.parse(JSON.stringify(value))`.
fn clone_value(v: &Value) -> Value {
    if js::is_undefined(v) || v.is_null() {
        return v.clone();
    }
    if let Some(x) = js::as_number(v) {
        if x.is_nan() || x.is_infinite() {
            return Value::Null;
        }
        if x == 0.0 {
            return Value::from(0i64);
        }
        return v.clone();
    }
    match v {
        Value::Null => Value::Null,
        Value::Bool(_) | Value::Number(_) | Value::String(_) => v.clone(),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| {
                    if js::is_undefined(item) {
                        Value::Null
                    } else {
                        clone_value(item)
                    }
                })
                .collect(),
        ),
        Value::Object(o) => {
            if o.len() == 1 {
                if let Some(date) = o.get("$date") {
                    return clone_value(date);
                }
                if o.contains_key("$regexp") || o.contains_key("$map") || o.contains_key("$set") {
                    return Value::Object(Map::new());
                }
            }
            Value::Object(
                o.iter()
                    .filter(|(_, value)| !js::is_undefined(value))
                    .map(|(key, value)| (key.clone(), clone_value(value)))
                    .collect(),
            )
        }
    }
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
    // `/^data:([^,]*),(.*)$/s` also requires the `data:` prefix before the comma.
    let prefix_len: usize = "data:".encode_utf16().count();
    if units.len() < prefix_len + 1
        || comma < prefix_len
        || units[..prefix_len] != "data:".encode_utf16().collect::<Vec<u16>>()[..]
    {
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

    let bytes = if is_base64 {
        let compact: Vec<u16> = data.iter().copied().filter(|&u| !unit_is_ws(u)).collect();
        // `/^[A-Za-z0-9+/]*={0,2}$/`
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
                || !(u <= 0x7f && (u as u8).is_ascii_alphanumeric() || u == 0x2b || u == 0x2f)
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
        ParsedDataUrl {
            mime_type,
            bytes: buffer_to_base64(&decoded),
            size_bytes: decoded.len() as f64,
        }
    } else {
        let data_text = units_to_string(&data);
        let decoded = decode_uri_component(&data_text)?.into_bytes();
        if decoded.is_empty() {
            return Err("Attachment data URL has no content.".to_string());
        }
        ParsedDataUrl {
            mime_type,
            bytes: buffer_to_base64(&decoded),
            size_bytes: decoded.len() as f64,
        }
    };
    Ok(bytes)
}

/// JavaScript `validateAttachmentSize`.
fn validate_attachment_size(filename: &Value, size_bytes: f64) -> Result<(), String> {
    if !size_bytes.is_finite() {
        return Ok(());
    }
    let name = units_to_string(&clean_text(filename));
    if size_bytes > 20.0 * 1024.0 * 1024.0 {
        return Err(format!(
            "Attachment '{name}' exceeds the 20 MiB per-file limit."
        ));
    }
    if extension_from_filename(filename) == "gif" && size_bytes > 2.0 * 1024.0 * 1024.0 {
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
        let name = clean_text(filename);
        let shown = if name.is_empty() {
            "attachment".to_string()
        } else {
            units_to_string(&name)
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

fn first_truthy(values: &[Value]) -> Value {
    for value in values {
        if js_truthy(value) {
            return value.clone();
        }
    }
    js::undefined()
}

/// JavaScript `normalizeAttachmentCandidate`.
fn normalize_attachment_candidate(candidate: &Value) -> Result<Option<Value>, String> {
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

fn value_str_eq(v: &Value, expected: &str) -> bool {
    match js::string_units(v) {
        Some(units) => units_to_string(&units) == expected,
        None => false,
    }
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
    normalize_attachment_candidate(&Value::Object(options))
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
fn normalize_open_ai_attachment_part(part: &Value) -> Result<Option<Value>, String> {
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
        return normalize_attachment_candidate(&Value::Object(candidate));
    }
    Ok(None)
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

/// JavaScript `validateAttachmentSet`.
fn validate_attachment_set(attachments: &[Value]) -> Result<(), String> {
    if attachments.len() > 5 {
        return Err("Too many attachments: maximum 5 files are supported.".to_string());
    }
    let mut total_bytes = 0.0f64;
    for attachment in attachments {
        let filename = js_get(attachment, "filename");
        let size_bytes = js::as_number(&js_get(attachment, "sizeBytes")).unwrap_or(f64::NAN);
        validate_attachment_size(&filename, size_bytes)?;
        if size_bytes.is_finite() {
            total_bytes += size_bytes;
        }
    }
    if total_bytes > 100.0 * 1024.0 * 1024.0 {
        return Err("Attachments exceed the 100 MiB total size limit.".to_string());
    }
    Ok(())
}

/// JavaScript `collectChatAttachments(messages)`.
fn collect_chat_attachments(messages: &Value) -> Result<Vec<Value>, String> {
    let mut attachments = Vec::new();
    if let Some(list) = messages.as_array() {
        for message in list {
            attachments.extend(collect(&js_get(message, "content"), &|part| {
                normalize_open_ai_attachment_part(part)
            })?);
        }
    }
    validate_attachment_set(&attachments)?;
    Ok(attachments)
}

// ----------------------------------------------------------------------------------------------
// Message and tool normalization
// ----------------------------------------------------------------------------------------------

/// `isOpenAiAttachmentPart`.
fn is_open_ai_attachment_part(part: &Value) -> bool {
    if js_typeof(part) != "object" || !js_truthy(part) || part.is_array() {
        return false;
    }
    let part_type = js_get(part, "type");
    ["input_image", "image_url", "input_file", "file", "document"]
        .iter()
        .any(|kind| value_str_eq(&part_type, kind))
}

/// `textFromContentPart`.
fn text_from_content_part(part: &Value) -> Vec<u16> {
    if js_typeof(part) == "string" {
        return js::string_units(part).unwrap_or_default();
    }
    if part.is_array() {
        let mut pieces: Vec<Vec<u16>> = Vec::new();
        for entry in part.as_array().cloned().unwrap_or_default() {
            let text = text_from_content_part(&entry);
            if !text.is_empty() {
                pieces.push(text);
            }
        }
        let mut out = Vec::new();
        for (i, piece) in pieces.iter().enumerate() {
            if i > 0 {
                push_str(&mut out, "\n");
            }
            push_units(&mut out, piece);
        }
        return out;
    }
    if !js_truthy(part) || js_typeof(part) != "object" {
        return Vec::new();
    }
    if is_open_ai_attachment_part(part) {
        return Vec::new();
    }
    let text = js_get(part, "text");
    if js_typeof(&text) == "string" {
        return js::string_units(&text).unwrap_or_default();
    }
    let content = js_get(part, "content");
    if js_typeof(&content) == "string" {
        return js::string_units(&content).unwrap_or_default();
    }
    let part_type = js_get(part, "type");
    if value_str_eq(&part_type, "input_text") && js_typeof(&text) == "string" {
        return js::string_units(&text).unwrap_or_default();
    }
    if value_str_eq(&part_type, "text") && js_typeof(&text) == "string" {
        return js::string_units(&text).unwrap_or_default();
    }
    if content.is_array() {
        return text_from_content_part(&content);
    }
    Vec::new()
}

/// `normalizeTextBlocks`.
fn normalize_text_blocks(content: &Value) -> Vec<Value> {
    let text = trim_units(&text_from_content_part(content));
    if text.is_empty() {
        return Vec::new();
    }
    let mut block = Map::new();
    block.insert("type".into(), Value::from("text"));
    block.insert("text".into(), js::utf16_string(&text));
    vec![Value::Object(block)]
}

fn text_block(text: &str) -> Value {
    let mut block = Map::new();
    block.insert("type".into(), Value::from("text"));
    block.insert("text".into(), Value::String(text.to_string()));
    Value::Object(block)
}

/// `normalizeChatTools`.
fn normalize_chat_tools(tools: &Value) -> Vec<Value> {
    let list = match tools {
        Value::Array(items) => items.clone(),
        _ => Vec::new(),
    };
    let mut out = Vec::new();
    for tool in &list {
        let tool_type = js_get(tool, "type");
        let function = js_get(tool, "function");
        let name = js_get(&function, "name");
        if !(value_str_eq(&tool_type, "function") && js_truthy(&name)) {
            continue;
        }
        let parameters = js_get(&function, "parameters");
        let input_schema = if js_truthy(&parameters) && js_typeof(&parameters) == "object" {
            clone_value(&parameters)
        } else {
            Value::Object(Map::new())
        };
        let mut entry = Map::new();
        entry.insert("kind".into(), Value::from("client"));
        entry.insert("name".into(), clean_text_value(&name));
        entry.insert(
            "description".into(),
            clean_text_value(&js_get(&function, "description")),
        );
        entry.insert("inputSchema".into(), input_schema);
        if !clean_text(&name).is_empty() {
            out.push(Value::Object(entry));
        }
    }
    out
}

/// `normalizeToolChoice`.
fn normalize_tool_choice(tool_choice: &Value) -> Value {
    let tool_type = js_get(tool_choice, "type");
    let function = js_get(tool_choice, "function");
    let name = js_get(&function, "name");
    if value_str_eq(&tool_type, "function") && js_truthy(&name) {
        let mut out = Map::new();
        out.insert("type".into(), Value::from("tool"));
        out.insert("name".into(), clean_text_value(&name));
        return Value::Object(out);
    }
    nullish_or(tool_choice, Value::String("auto".to_string()))
}

/// `normalizeAssistantToolCalls`.
fn normalize_assistant_tool_calls(tool_calls: &Value) -> Vec<Value> {
    let list = match tool_calls {
        Value::Array(items) => items.clone(),
        _ => Vec::new(),
    };
    let mut out = Vec::new();
    for tool_call in &list {
        let tool_call_type = js_get(tool_call, "type");
        let function = js_get(tool_call, "function");
        let name = js_get(&function, "name");
        if !(value_str_eq(&tool_call_type, "function") && js_truthy(&name)) {
            continue;
        }
        let arguments = js_get(&function, "arguments");
        let mut input = Value::Object(Map::new());
        if js_typeof(&arguments) == "string" {
            let text = units_to_string(&js::string_units(&arguments).unwrap_or_default());
            let parsed = if text.is_empty() {
                js_parse("{}")
            } else {
                js_parse(&text)
            };
            match parsed {
                Ok(value) => input = value,
                Err(_) => {
                    let mut fallback = Map::new();
                    fallback.insert("arguments".into(), arguments);
                    input = Value::Object(fallback);
                }
            }
        }
        let id = clean_text(&js_get(tool_call, "id"));
        let id = if !id.is_empty() {
            js::utf16_string(&id)
        } else {
            Value::String(random_id("call"))
        };
        let mut entry = Map::new();
        entry.insert("type".into(), Value::from("tool_use"));
        entry.insert("id".into(), id);
        entry.insert("name".into(), clean_text_value(&name));
        entry.insert("input".into(), input);
        out.push(Value::Object(entry));
    }
    out
}

/// `normalizeChatMessages`.
fn normalize_chat_messages(messages: &Value) -> (Vec<Value>, Vec<Value>) {
    let mut system = Vec::new();
    let mut normalized_messages = Vec::new();
    let list = match messages {
        Value::Array(items) => items.clone(),
        _ => Vec::new(),
    };
    for message in &list {
        let role_units = clean_text(&js_get(message, "role"));
        let role = if role_units.is_empty() {
            "user".to_string()
        } else {
            units_to_string(&role_units)
        };
        let text_blocks = normalize_text_blocks(&js_get(message, "content"));

        if role == "system" || role == "developer" {
            for block in &text_blocks {
                system.push(js_get(block, "text"));
            }
            continue;
        }

        if role == "tool" || role == "function" {
            let tool_call_id = clean_text(&js_get(message, "tool_call_id"));
            let tool_use_id = if !tool_call_id.is_empty() {
                tool_call_id
            } else {
                clean_text(&js_get(message, "name"))
            };
            if !text_blocks.is_empty() || !tool_use_id.is_empty() {
                let tool_use_id_value = if !tool_use_id.is_empty() {
                    js::utf16_string(&tool_use_id)
                } else {
                    Value::String(random_id("call"))
                };
                let content = if !text_blocks.is_empty() {
                    Value::Array(text_blocks.clone())
                } else {
                    Value::Array(vec![text_block("")])
                };
                let mut result = Map::new();
                result.insert("type".into(), Value::from("tool_result"));
                result.insert("tool_use_id".into(), tool_use_id_value);
                result.insert("is_error".into(), Value::Bool(false));
                result.insert("content".into(), content);
                let mut entry = Map::new();
                entry.insert("role".into(), Value::from("user"));
                entry.insert("content".into(), Value::Array(vec![Value::Object(result)]));
                normalized_messages.push(Value::Object(entry));
            }
            continue;
        }

        if role == "assistant" {
            let mut content = text_blocks.clone();
            content.extend(normalize_assistant_tool_calls(&js_get(
                message,
                "tool_calls",
            )));
            if !content.is_empty() {
                let mut entry = Map::new();
                entry.insert("role".into(), Value::from("assistant"));
                entry.insert("content".into(), Value::Array(content));
                normalized_messages.push(Value::Object(entry));
            }
            continue;
        }

        if !text_blocks.is_empty() {
            let mut entry = Map::new();
            entry.insert("role".into(), js::utf16_string(&role_units));
            entry.insert("content".into(), Value::Array(text_blocks));
            normalized_messages.push(Value::Object(entry));
        }
    }

    (system, normalized_messages)
}

/// `ensureMessageForAttachments`.
fn ensure_message_for_attachments(messages: Vec<Value>, attachments: &[Value]) -> Vec<Value> {
    if !messages.is_empty() || attachments.is_empty() {
        return messages;
    }
    let mut entry = Map::new();
    entry.insert("role".into(), Value::from("user"));
    entry.insert(
        "content".into(),
        Value::Array(vec![text_block("Please analyze the attached file(s).")]),
    );
    vec![Value::Object(entry)]
}

/// JavaScript `Number.isFinite` over an already coerced number.
fn finite_number(body: &Value, key: &str) -> Option<f64> {
    let value = js_number(&js_get(body, key));
    if value.is_finite() && value > 0.0 {
        Some(value)
    } else {
        None
    }
}

fn enabled_thinking(units: &[u16]) -> Value {
    let mut out = Map::new();
    out.insert("type".into(), Value::from("enabled"));
    out.insert("effort".into(), js::utf16_string(units));
    Value::Object(out)
}

pub fn normalize_chat_completions_request(body: serde_json::Value) -> Result<Value, String> {
    let messages_value = js_get(&body, "messages");
    let (system, messages) = normalize_chat_messages(&messages_value);
    let attachments = collect_chat_attachments(&messages_value)?;
    let messages = ensure_message_for_attachments(messages, &attachments);

    let model = js_get(&body, "model");
    let requested_model = if js_typeof(&model) == "string" {
        let trimmed = trim_units(&js::string_units(&model).unwrap_or_default());
        if trimmed.is_empty() {
            Value::String("tabbit/priority".to_string())
        } else {
            js::utf16_string(&trimmed)
        }
    } else {
        Value::String("tabbit/priority".to_string())
    };
    let public_model = if js_truthy(&model) {
        model
    } else {
        Value::String("tabbit/priority".to_string())
    };

    let metadata_value = js_get(&body, "metadata");
    let metadata = if js_truthy(&metadata_value) && js_typeof(&metadata_value) == "object" {
        clone_value(&metadata_value)
    } else {
        Value::Object(Map::new())
    };

    let thinking = nullish_or(&js_get(&body, "thinking"), Value::Null);
    let thinking = if !js::is_undefined(&thinking) && !thinking.is_null() {
        thinking
    } else {
        let effort = js_get(&body, "reasoning_effort");
        if js_truthy(&effort) {
            enabled_thinking(&js_to_units(&effort))
        } else {
            let reasoning_effort = js_get(&js_get(&body, "reasoning"), "effort");
            if js_truthy(&reasoning_effort) {
                enabled_thinking(&js_to_units(&reasoning_effort))
            } else {
                Value::Null
            }
        }
    };

    let mut tools = Map::new();
    tools.insert(
        "client".into(),
        Value::Array(normalize_chat_tools(&js_get(&body, "tools"))),
    );
    tools.insert("server".into(), Value::Array(Vec::new()));

    let mut out = Map::new();
    out.insert("protocol".into(), Value::from("openai-chat-completions"));
    out.insert("requestedModel".into(), requested_model);
    out.insert("publicModel".into(), public_model);
    out.insert("system".into(), Value::Array(system));
    out.insert("messages".into(), Value::Array(messages));
    out.insert("attachments".into(), Value::Array(attachments));
    out.insert("tools".into(), Value::Object(tools));
    out.insert(
        "toolChoice".into(),
        normalize_tool_choice(&js_get(&body, "tool_choice")),
    );
    out.insert("metadata".into(), metadata);
    out.insert(
        "stream".into(),
        Value::Bool(js_truthy(&js_get(&body, "stream"))),
    );
    out.insert(
        "maxOutputTokens".into(),
        match finite_number(&body, "max_completion_tokens") {
            Some(value) => js::number(value),
            None => match finite_number(&body, "max_tokens") {
                Some(value) => js::number(value),
                None => Value::Null,
            },
        },
    );
    out.insert("thinking".into(), thinking);
    out.insert("rawBody".into(), clone_value(&body));
    Ok(Value::Object(out))
}

/// JavaScript `a + b`.
fn js_add(a: &Value, b: &Value) -> Value {
    if js_typeof(a) == "string" || js_typeof(b) == "string" {
        let mut out = js_to_units(a);
        push_units(&mut out, &js_to_units(b));
        return js::utf16_string(&out);
    }
    js::number(js_number(a) + js_number(b))
}

/// `responseUsage(usageEstimate = {})`.
fn response_usage(usage_estimate: &Value) -> Value {
    let estimate = nullish_or(usage_estimate, Value::Object(Map::new()));
    let input = js_get(&estimate, "input_tokens");
    let input_tokens = if js_truthy(&input) {
        input
    } else {
        js::number(1.0)
    };
    let output = js_get(&estimate, "output_tokens");
    let output_tokens = if js_truthy(&output) {
        output
    } else {
        js::number(1.0)
    };
    let total = js_get(&estimate, "total_tokens");
    let total_tokens = if js_truthy(&total) {
        total
    } else {
        js_add(&input_tokens, &output_tokens)
    };
    let mut out = Map::new();
    out.insert("prompt_tokens".into(), input_tokens);
    out.insert("completion_tokens".into(), output_tokens);
    out.insert("total_tokens".into(), total_tokens);
    Value::Object(out)
}

/// A final Chat Completions message tool call: the wire format has no `index` there (only
/// streamed deltas carry one).
fn block_to_tool_call_message(block: &Value) -> Value {
    let mut out = block_to_tool_call(block, 0);
    if let Value::Object(object) = &mut out {
        object.remove("index");
    }
    out
}

/// `blockToToolCall(block, index)`.
fn block_to_tool_call(block: &Value, index: usize) -> Value {
    let id = js_get(block, "id");
    let id = if js_truthy(&id) {
        id
    } else {
        Value::String(random_id("call"))
    };
    let input = js_get(block, "input");
    let input = if js_truthy(&input) {
        input
    } else {
        Value::Object(Map::new())
    };
    let arguments = js::utf16_string(&js_stringify(&input));
    let mut function = Map::new();
    function.insert("name".into(), js_get(block, "name"));
    function.insert("arguments".into(), arguments);
    let mut out = Map::new();
    out.insert("id".into(), id);
    out.insert("type".into(), Value::from("function"));
    out.insert("function".into(), Value::Object(function));
    out.insert("index".into(), js::number(index as f64));
    Value::Object(out)
}

fn property(v: &Value, key: &str) -> Result<Value, String> {
    match v {
        Value::Null => Err(format!(
            "TypeError: Cannot read properties of null (reading '{key}')"
        )),
        Value::Object(_) if js::is_undefined(v) => Err(format!(
            "TypeError: Cannot read properties of undefined (reading '{key}')"
        )),
        _ => Ok(js_get(v, key)),
    }
}

fn filter_blocks(v: &Value) -> Result<Vec<Value>, String> {
    match v {
        Value::Null => {
            Err("TypeError: Cannot read properties of null (reading 'filter')".to_string())
        }
        Value::Object(_) if js::is_undefined(v) => {
            Err("TypeError: Cannot read properties of undefined (reading 'filter')".to_string())
        }
        Value::Array(items) => Ok(items.clone()),
        _ => Err("TypeError: sessionResult.contentBlocks.filter is not a function".to_string()),
    }
}

fn content_blocks(session_result: &Value) -> Result<Vec<Value>, String> {
    let blocks = property(session_result, "contentBlocks")?;
    filter_blocks(&blocks)
}

/// JS reads `block.type` on every element before filtering: null/undefined throw.
fn check_block_type_readable(block: &Value) -> Result<(), String> {
    match block {
        Value::Null => {
            Err("TypeError: Cannot read properties of null (reading 'type')".to_string())
        }
        Value::Object(_) if js::is_undefined(block) => {
            Err("TypeError: Cannot read properties of undefined (reading 'type')".to_string())
        }
        _ => Ok(()),
    }
}

fn check_blocks_readable(blocks: &[Value]) -> Result<(), String> {
    for block in blocks {
        check_block_type_readable(block)?;
    }
    Ok(())
}

/// `messageFromBlocks(blocks)`.
fn message_from_blocks(blocks: &[Value]) -> Result<(Value, String), String> {
    check_blocks_readable(blocks)?;
    let mut texts: Vec<Vec<u16>> = Vec::new();
    for block in blocks {
        let block_type = js_get(block, "type");
        let text = js_get(block, "text");
        if value_str_eq(&block_type, "text") && js_typeof(&text) == "string" {
            texts.push(js::string_units(&text).unwrap_or_default());
        }
    }
    let mut joined: Vec<u16> = Vec::new();
    for (i, text) in texts.iter().enumerate() {
        if i > 0 {
            push_str(&mut joined, "\n\n");
        }
        push_units(&mut joined, text);
    }
    let text = trim_units(&joined);

    let mut tool_calls = Vec::new();
    for block in blocks
        .iter()
        .filter(|block| value_str_eq(&js_get(block, "type"), "tool_use"))
    {
        tool_calls.push(block_to_tool_call_message(block));
    }

    let has_tool_calls = !tool_calls.is_empty();
    let mut message = Map::new();
    message.insert("role".into(), Value::from("assistant"));
    message.insert(
        "content".into(),
        if has_tool_calls {
            Value::Null
        } else {
            js::utf16_string(&text)
        },
    );
    if has_tool_calls {
        message.insert("tool_calls".into(), Value::Array(tool_calls));
    }
    let finish_reason = if has_tool_calls { "tool_calls" } else { "stop" }.to_string();
    Ok((Value::Object(message), finish_reason))
}

pub fn build_chat_completion_response(
    normalized_request: serde_json::Value,
    session_result: serde_json::Value,
) -> Result<Value, String> {
    let blocks = content_blocks(&session_result)?;
    let (message, mut finish_reason) = message_from_blocks(&blocks)?;
    if finish_reason == "stop" {
        let stop = js_get(&session_result, "stopReason");
        if matches!(stop.as_str(), Some("max_tokens") | Some("length")) {
            finish_reason = "length".to_string();
        }
    }

    let id = Value::String(random_id("chatcmpl"));
    let created = js::number((pinned::now_ms() / 1000.0).floor());
    let selected_model = property(&session_result, "selectedModel")?;
    let public_model = property(&normalized_request, "publicModel")?;
    let model = if js_truthy(&selected_model) {
        selected_model
    } else {
        public_model
    };

    let mut choice = Map::new();
    choice.insert("index".into(), js::number(0.0));
    choice.insert("message".into(), message);
    choice.insert("logprobs".into(), Value::Null);
    choice.insert("finish_reason".into(), Value::String(finish_reason));

    let mut out = Map::new();
    out.insert("id".into(), id);
    out.insert("object".into(), Value::from("chat.completion"));
    out.insert("created".into(), created);
    out.insert("model".into(), model);
    out.insert("choices".into(), Value::Array(vec![Value::Object(choice)]));
    out.insert(
        "usage".into(),
        response_usage(&property(&session_result, "usageEstimate")?),
    );
    out.insert("system_fingerprint".into(), Value::Null);
    Ok(Value::Object(out))
}

// ----------------------------------------------------------------------------------------------
// `streamChatCompletionResponse`
// ----------------------------------------------------------------------------------------------

/// A function can only arrive as the `{"$function": name}` marker; anything else is not callable.
fn is_function(v: &Value) -> bool {
    match v {
        Value::Object(m) if m.len() == 1 => matches!(m.get("$function"), Some(Value::String(_))),
        _ => false,
    }
}

/// `res[name](...)`. The source calls it on a Node response; over JSON `res` carries no function,
/// so the call fails exactly where JavaScript would.
fn call_res(res: &Value, name: &str) -> Result<(), String> {
    let method = property(res, name)?;
    if !is_function(&method) {
        return Err(format!("TypeError: res.{name} is not a function"));
    }
    Ok(())
}

/// JavaScript `text.match(/[\s\S]{1,80}/g) ?? []`: runs of at most 80 UTF-16 code units.
fn split_text_chunks(units: &[u16]) -> Vec<Vec<u16>> {
    units.chunks(80).map(|chunk| chunk.to_vec()).collect()
}

fn sse_event(payload: &Value) -> String {
    format!(
        "data: {}\n\n",
        serde_json::to_string(payload).unwrap_or_default()
    )
}

/// The `data: ...` events the source writes, in order. `res` is only read: JSON carries no `write`
/// or `writeHead`, so the first call reports the failure the original would report.
fn sse_events(
    res: &Value,
    id: &Value,
    created: &Value,
    model: &Value,
    text: &[u16],
    tool_calls: &[Value],
    include_role: bool,
) -> Result<Vec<String>, String> {
    let mut events = Vec::new();

    let base_chunk = || {
        let mut chunk = Map::new();
        chunk.insert("id".into(), id.clone());
        chunk.insert("object".into(), Value::from("chat.completion.chunk"));
        chunk.insert("created".into(), created.clone());
        chunk.insert("model".into(), model.clone());
        chunk.insert("system_fingerprint".into(), Value::Null);
        chunk
    };

    let choice = |delta: Vec<(String, Value)>, finish_reason: Option<&str>| {
        let mut delta_map = Map::new();
        for (key, value) in delta {
            delta_map.insert(key, value);
        }
        let mut out = Map::new();
        out.insert("index".into(), js::number(0.0));
        out.insert("delta".into(), Value::Object(delta_map));
        out.insert("logprobs".into(), Value::Null);
        out.insert(
            "finish_reason".into(),
            match finish_reason {
                Some(reason) => Value::String(reason.to_string()),
                None => Value::Null,
            },
        );
        Value::Object(out)
    };

    let mut write = |chunk: Map<String, Value>| -> Result<(), String> {
        let payload = Value::Object(chunk);
        call_res(res, "write")?;
        events.push(sse_event(&payload));
        Ok(())
    };

    if include_role {
        let mut chunk = base_chunk();
        chunk.insert(
            "choices".into(),
            Value::Array(vec![choice(
                vec![("role".into(), Value::from("assistant"))],
                None,
            )]),
        );
        write(chunk)?;
    }

    if !tool_calls.is_empty() {
        let mut chunk = base_chunk();
        chunk.insert(
            "choices".into(),
            Value::Array(vec![choice(
                vec![("tool_calls".into(), Value::Array(tool_calls.to_vec()))],
                None,
            )]),
        );
        write(chunk)?;

        let mut chunk = base_chunk();
        chunk.insert(
            "choices".into(),
            Value::Array(vec![choice(Vec::new(), Some("tool_calls"))]),
        );
        write(chunk)?;
        // The original always writes `data: [DONE]` and ends after a tool-call stream.
        call_res(res, "write")?;
        events.push("data: [DONE]\n\n".to_string());
        call_res(res, "end")?;
        return Ok(events);
    }

    for chunk_units in split_text_chunks(text) {
        let mut chunk = base_chunk();
        chunk.insert(
            "choices".into(),
            Value::Array(vec![choice(
                vec![("content".into(), js::utf16_string(&chunk_units))],
                None,
            )]),
        );
        write(chunk)?;
    }

    let mut chunk = base_chunk();
    chunk.insert(
        "choices".into(),
        Value::Array(vec![choice(Vec::new(), Some("stop"))]),
    );
    write(chunk)?;

    // `res.write("data: [DONE]\n\n")`.
    call_res(res, "write")?;
    events.push("data: [DONE]\n\n".to_string());
    // `res.end()`.
    call_res(res, "end")?;
    Ok(events)
}

/// Port of `streamChatCompletionResponse` (`src/openai-chat.js:300`).
pub fn stream_chat_completion_response(
    res: Value,
    normalized_request: serde_json::Value,
    session_result: serde_json::Value,
    options: serde_json::Value,
) -> Result<Value, String> {
    // `const { preopened = false, includeRole = true } = options`.
    let options = if js::is_undefined(&options) {
        Value::Object(Map::new())
    } else {
        options
    };
    let preopened = property(&options, "preopened")?;
    let preopened = if js::is_undefined(&preopened) {
        Value::Bool(false)
    } else {
        preopened
    };
    let include_role = property(&options, "includeRole")?;
    let include_role = if js::is_undefined(&include_role) {
        Value::Bool(true)
    } else {
        include_role
    };

    let id = Value::String(random_id("chatcmpl"));
    let created = js::number((pinned::now_ms() / 1000.0).floor());
    let selected_model = property(&session_result, "selectedModel")?;
    let public_model = property(&normalized_request, "publicModel")?;
    let model = if js_truthy(&selected_model) {
        selected_model
    } else {
        public_model
    };

    let blocks = content_blocks(&session_result)?;
    check_blocks_readable(&blocks)?;
    let mut texts: Vec<Vec<u16>> = Vec::new();
    for block in &blocks {
        let block_type = js_get(block, "type");
        let text = js_get(block, "text");
        if value_str_eq(&block_type, "text") && js_typeof(&text) == "string" {
            texts.push(js::string_units(&text).unwrap_or_default());
        }
    }
    let mut joined: Vec<u16> = Vec::new();
    for (i, text) in texts.iter().enumerate() {
        if i > 0 {
            push_str(&mut joined, "\n\n");
        }
        push_units(&mut joined, text);
    }
    let text = trim_units(&joined);

    let mut tool_calls = Vec::new();
    for (index, block) in blocks
        .iter()
        .filter(|block| value_str_eq(&js_get(block, "type"), "tool_use"))
        .enumerate()
    {
        tool_calls.push(block_to_tool_call(block, index));
    }

    // `if (!preopened) res.writeHead(200, { cache-control, connection, content-type })`.
    if !js_truthy(&preopened) {
        call_res(&res, "writeHead")?;
    }

    sse_events(
        &res,
        &id,
        &created,
        &model,
        &text,
        &tool_calls,
        js_truthy(&include_role),
    )?;
    Ok(Value::Null)
}

// ----------------------------------------------------------------------------------------------
// Plain-data SSE framing (no `res` crosses the bridge)
// ----------------------------------------------------------------------------------------------

/// Same `data: ...` frames `streamChatCompletionResponse` writes, built from data only.
fn build_chat_frames(
    id: &Value,
    created: &Value,
    model: &Value,
    text: &[u16],
    tool_calls: &[Value],
    include_role: bool,
) -> Vec<String> {
    let mut events = Vec::new();

    let base_chunk = || {
        let mut chunk = Map::new();
        chunk.insert("id".into(), id.clone());
        chunk.insert("object".into(), Value::from("chat.completion.chunk"));
        chunk.insert("created".into(), created.clone());
        chunk.insert("model".into(), model.clone());
        chunk.insert("system_fingerprint".into(), Value::Null);
        chunk
    };

    let choice = |delta: Vec<(String, Value)>, finish_reason: Option<&str>| {
        let mut delta_map = Map::new();
        for (key, value) in delta {
            delta_map.insert(key, value);
        }
        let mut out = Map::new();
        out.insert("index".into(), js::number(0.0));
        out.insert("delta".into(), Value::Object(delta_map));
        out.insert("logprobs".into(), Value::Null);
        out.insert(
            "finish_reason".into(),
            match finish_reason {
                Some(reason) => Value::String(reason.to_string()),
                None => Value::Null,
            },
        );
        Value::Object(out)
    };

    let mut push = |chunk: Map<String, Value>| {
        events.push(sse_event(&Value::Object(chunk)));
    };

    if include_role {
        let mut chunk = base_chunk();
        chunk.insert(
            "choices".into(),
            Value::Array(vec![choice(
                vec![("role".into(), Value::from("assistant"))],
                None,
            )]),
        );
        push(chunk);
    }

    if !tool_calls.is_empty() {
        let mut chunk = base_chunk();
        chunk.insert(
            "choices".into(),
            Value::Array(vec![choice(
                vec![("tool_calls".into(), Value::Array(tool_calls.to_vec()))],
                None,
            )]),
        );
        push(chunk);

        let mut chunk = base_chunk();
        chunk.insert(
            "choices".into(),
            Value::Array(vec![choice(Vec::new(), Some("tool_calls"))]),
        );
        push(chunk);
        events.push("data: [DONE]\n\n".to_string());
        return events;
    }

    for chunk_units in split_text_chunks(text) {
        let mut chunk = base_chunk();
        chunk.insert(
            "choices".into(),
            Value::Array(vec![choice(
                vec![("content".into(), js::utf16_string(&chunk_units))],
                None,
            )]),
        );
        push(chunk);
    }

    let mut chunk = base_chunk();
    chunk.insert(
        "choices".into(),
        Value::Array(vec![choice(Vec::new(), Some("stop"))]),
    );
    push(chunk);
    events.push("data: [DONE]\n\n".to_string());
    events
}

/// Frames for the JS writer: `res.writeHead`/`write`/`end` stay in JavaScript, so no live
/// response object is ever encoded through napi (which would recurse on its cycles).
pub fn build_chat_sse_frames(
    normalized_request: serde_json::Value,
    session_result: serde_json::Value,
    options: serde_json::Value,
) -> Result<Value, String> {
    let options = if js::is_undefined(&options) {
        Value::Object(Map::new())
    } else {
        options
    };
    let include_role = property(&options, "includeRole")?;
    let include_role = if js::is_undefined(&include_role) {
        true
    } else {
        js_truthy(&include_role)
    };

    let id = Value::String(random_id("chatcmpl"));
    let created = js::number((pinned::now_ms() / 1000.0).floor());
    let selected_model = property(&session_result, "selectedModel")?;
    let public_model = property(&normalized_request, "publicModel")?;
    let model = if js_truthy(&selected_model) {
        selected_model
    } else {
        public_model
    };

    let blocks = content_blocks(&session_result)?;
    check_blocks_readable(&blocks)?;
    let mut texts: Vec<Vec<u16>> = Vec::new();
    for block in &blocks {
        let block_type = js_get(block, "type");
        let text = js_get(block, "text");
        if value_str_eq(&block_type, "text") && js_typeof(&text) == "string" {
            texts.push(js::string_units(&text).unwrap_or_default());
        }
    }
    let mut joined: Vec<u16> = Vec::new();
    for (i, text) in texts.iter().enumerate() {
        if i > 0 {
            push_str(&mut joined, "\n\n");
        }
        push_units(&mut joined, text);
    }
    let text = trim_units(&joined);

    let mut tool_calls = Vec::new();
    for (index, block) in blocks
        .iter()
        .filter(|block| value_str_eq(&js_get(block, "type"), "tool_use"))
        .enumerate()
    {
        tool_calls.push(block_to_tool_call(block, index));
    }

    let frames = build_chat_frames(&id, &created, &model, &text, &tool_calls, include_role);
    Ok(Value::Array(
        frames.into_iter().map(Value::String).collect(),
    ))
}
