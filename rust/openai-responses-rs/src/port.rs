//! The Rust port of `src/openai-responses.js`.
//!
//! Replace each `unimplemented!` with the port of the source function. Return `Err` where
//! the source throws or raises: the caller gets an error there too. After changing a
//! signature, run `rust-anything refresh` to regenerate the bindings. `rust-anything diff` checks
//! behavior against what the source recorded.

#![forbid(unsafe_code)]

mod pinned;

use serde_json::{Map, Value};

use crate::js;

// ---- JS value helpers -------------------------------------------------------------------------

/// JS `typeof` for a value that crossed the bridge.
fn js_typeof(v: &Value) -> &'static str {
    match v {
        Value::Null => "object",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "object",
        Value::Object(_) if js::is_undefined(v) => "undefined",
        // A `$utf16` marker is a JS string whose code units do not form valid UTF-8.
        Value::Object(_) if js::string_units(v).is_some() => "string",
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

/// `??`: the right-hand side only when the left is `undefined` or `null`.
fn nullish_or(v: &Value, fallback: Value) -> Value {
    if js::is_undefined(v) || v.is_null() {
        fallback
    } else {
        v.clone()
    }
}

/// `body[key] ?? fallback`, cloning the value at most once and never drawing the `undefined`
/// marker for a key that is not there.
fn field_or(body: &Value, key: &str, fallback: Value) -> Value {
    match body.get(key) {
        Some(value) if !js::is_undefined(value) && !value.is_null() => value.clone(),
        _ => fallback,
    }
}

/// JS `String(v)` (`+` coercion) as UTF-16 code units.
fn js_to_units(v: &Value) -> Vec<u16> {
    if let Some(units) = js::string_units(v) {
        return units;
    }
    match v {
        Value::String(s) => s.encode_utf16().collect(),
        Value::Number(n) => js::number_to_string(n.as_f64().unwrap_or(f64::NAN))
            .encode_utf16()
            .collect(),
        Value::Bool(b) => if *b { "true" } else { "false" }.encode_utf16().collect(),
        Value::Null => "null".encode_utf16().collect(),
        Value::Array(_) => {
            let items = v.as_array().unwrap();
            let mut out = Vec::new();
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.extend_from_slice(&",".encode_utf16().collect::<Vec<u16>>());
                }
                out.extend_from_slice(&js_to_units(item));
            }
            out
        }
        // An object with no `toString` of its own: `[object Object]`.
        _ => "[object Object]".encode_utf16().collect(),
    }
}

fn units_eq(a: &[u16], b: &[u16]) -> bool {
    a == b
}

fn units_start_with(a: &[u16], b: &[u16]) -> bool {
    a.len() >= b.len() && a[..b.len()] == *b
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

/// `text.match(/[\s\S]{1,80}/g)`: the string cut into pieces of at most 80 code units.
fn split_units(units: &[u16]) -> Vec<Vec<u16>> {
    units.chunks(80).map(|c| c.to_vec()).collect()
}

// ---- `crypto.randomUUID` ------------------------------------------------------------------

/// A v4 UUID drawn from the pinned generator, the way the pinned original draws it.
fn random_uuid() -> String {
    let draws = pinned::next_u32_batch(16);
    let mut bytes = [0u8; 16];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = (draws[i] as f64 / 4_294_967_296.0 * 256.0).floor() as u8;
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

// ---- the source's helpers -----------------------------------------------------------------

/// `createTextItem(text, itemId)`.
fn create_text_item(text: &Value, item_id: Option<String>) -> Value {
    let id = item_id.unwrap_or_else(|| format!("msg_{}", random_uuid()));
    let mut part = Map::new();
    part.insert("type".into(), Value::from("output_text"));
    part.insert("text".into(), text.clone());
    part.insert("annotations".into(), Value::Array(Vec::new()));
    let mut item = Map::new();
    item.insert("id".into(), Value::from(id));
    item.insert("type".into(), Value::from("message"));
    item.insert("role".into(), Value::from("assistant"));
    item.insert("status".into(), Value::from("completed"));
    item.insert("content".into(), Value::Array(vec![Value::Object(part)]));
    Value::Object(item)
}

/// `baseResponse(body, model, output)`.
fn base_response(body: &Value, model: &Value, output: Vec<Value>) -> Value {
    let mut out = Map::new();
    out.insert("id".into(), Value::from(format!("resp_{}", random_uuid())));
    out.insert("object".into(), Value::from("response"));
    out.insert(
        "created_at".into(),
        js::number((pinned::now_ms() / 1000.0).floor()),
    );
    out.insert("status".into(), Value::from("completed"));
    out.insert("error".into(), Value::Null);
    out.insert("incomplete_details".into(), Value::Null);
    out.insert(
        "instructions".into(),
        field_or(body, "instructions", Value::Null),
    );
    out.insert(
        "max_output_tokens".into(),
        field_or(body, "max_output_tokens", Value::Null),
    );
    out.insert("model".into(), model.clone());
    out.insert("output".into(), Value::Array(output));
    out.insert("parallel_tool_calls".into(), Value::Bool(true));
    out.insert(
        "previous_response_id".into(),
        field_or(body, "previous_response_id", Value::Null),
    );
    let mut reasoning = Map::new();
    let effort = match body.get("reasoning") {
        Some(value) => field_or(value, "effort", Value::Null),
        None => Value::Null,
    };
    reasoning.insert("effort".into(), effort);
    reasoning.insert("summary".into(), Value::Null);
    out.insert("reasoning".into(), Value::Object(reasoning));
    out.insert("store".into(), field_or(body, "store", Value::Bool(false)));
    out.insert(
        "temperature".into(),
        field_or(body, "temperature", js::number(1.0)),
    );
    let mut format = Map::new();
    format.insert("type".into(), Value::from("text"));
    let mut text = Map::new();
    text.insert("format".into(), Value::Object(format));
    out.insert("text".into(), Value::Object(text));
    out.insert(
        "tool_choice".into(),
        field_or(body, "tool_choice", Value::from("auto")),
    );
    out.insert(
        "tools".into(),
        field_or(body, "tools", Value::Array(Vec::new())),
    );
    out.insert("top_p".into(), field_or(body, "top_p", js::number(1.0)));
    out.insert(
        "truncation".into(),
        field_or(body, "truncation", Value::from("disabled")),
    );
    let mut usage = Map::new();
    usage.insert("input_tokens".into(), Value::from(1));
    usage.insert("output_tokens".into(), Value::from(1));
    usage.insert("total_tokens".into(), Value::from(2));
    out.insert("usage".into(), Value::Object(usage));
    out.insert("user".into(), field_or(body, "user", Value::Null));
    out.insert(
        "metadata".into(),
        field_or(body, "metadata", Value::Object(Map::new())),
    );
    Value::Object(out)
}

// ---- `extractPrompt` ----------------------------------------------------------------------

/// Pushes `String(value).trim()` when it is a JS string that trims to something.
fn push_trimmed_string(chunks: &mut Vec<Vec<u16>>, value: &Value) {
    if let Value::String(text) = value {
        let trimmed = text.trim();
        if !trimmed.is_empty() {
            chunks.push(trimmed.encode_utf16().collect());
        }
        return;
    }
    let trimmed = trim_units(&js::string_units(value).unwrap_or_default());
    if !trimmed.is_empty() {
        chunks.push(trimmed);
    }
}

/// `pushTextParts(target, value)`.
fn push_text_parts(chunks: &mut Vec<Vec<u16>>, value: &Value) {
    if !js_truthy(value) {
        return;
    }

    if js_typeof(value) == "string" {
        push_trimmed_string(chunks, value);
        return;
    }

    if let Some(items) = value.as_array() {
        for item in items {
            push_text_parts(chunks, item);
        }
        return;
    }

    if js_typeof(value) != "object" {
        return;
    }

    if let Some(text) = value.get("text")
        && js_typeof(text) == "string"
    {
        push_trimmed_string(chunks, text);
    }

    let content = value.get("content");
    if let Some(content) = content.filter(|content| js_typeof(content) == "string") {
        push_trimmed_string(chunks, content);
        return;
    }

    if let Some(items) = content.and_then(|content| content.as_array()) {
        for item in items {
            push_text_parts(chunks, item);
        }
    }
}

/// Port of `extractPrompt` (`src/openai-responses.js:19`).
pub fn extract_prompt(body: serde_json::Value) -> Result<serde_json::Value, String> {
    let input = body.get("input");

    if input.is_some_and(|input| js_typeof(input) == "string") {
        return Ok(input.cloned().unwrap_or_default());
    }

    if let Some(items) = input.and_then(|input| input.as_array()) {
        let mut chunks: Vec<Vec<u16>> = Vec::new();
        for item in items {
            push_text_parts(&mut chunks, item);
        }
        let mut joined: Vec<u16> = Vec::new();
        for (i, chunk) in chunks.iter().enumerate() {
            if i > 0 {
                joined.extend_from_slice(&[0x0a, 0x0a]);
            }
            joined.extend_from_slice(chunk);
        }
        return Ok(js::utf16_string(&trim_units(&joined)));
    }

    Ok(Value::String(String::new()))
}

/// Port of `buildTextResponse` (`src/openai-responses.js:108`).
pub fn build_text_response(
    body: serde_json::Value,
    text: serde_json::Value,
    model: serde_json::Value,
) -> Result<serde_json::Value, String> {
    // The argument list is evaluated first, so the message id is drawn before the response id.
    let item = create_text_item(&text, None);
    Ok(base_response(&body, &model, vec![item]))
}

// ---- `createTextResponseStream` -----------------------------------------------------------

/// The SSE stream the source builds. Its closures write to `res`, which a JSON transport cannot
/// carry, so the port keeps the events they would write in `events`.
#[allow(dead_code)]
struct TextResponseStream {
    response: Value,
    response_id: Value,
    item_id: String,
    preopened: Value,
    started: bool,
    emitted: Vec<u16>,
    ended: bool,
    sequence_number: u64,
    heads: usize,
    events: Vec<String>,
}

#[allow(dead_code)]
impl TextResponseStream {
    fn next_sequence_number(&mut self) -> u64 {
        self.sequence_number += 1;
        self.sequence_number
    }

    /// `{ ...response, ...overrides }`, keeping the original key positions.
    fn with_overrides(&self, overrides: Vec<(String, Value)>) -> Value {
        let mut out = match &self.response {
            Value::Object(m) => m.clone(),
            _ => Map::new(),
        };
        for (k, v) in overrides {
            out.insert(k, v);
        }
        Value::Object(out)
    }

    /// `writeSseEvent(res, event, data, sequenceNumber)`.
    fn write_event(&mut self, event: &str, data: Vec<(String, Value)>) {
        let mut payload = Map::new();
        payload.insert("type".into(), Value::from(event));
        payload.insert(
            "sequence_number".into(),
            js::number(self.next_sequence_number() as f64),
        );
        for (k, v) in data {
            payload.insert(k, v);
        }
        let json = serde_json::to_string(&Value::Object(payload)).unwrap_or_default();
        self.events
            .push(format!("event: {event}\ndata: {json}\n\n"));
    }

    fn ensure_started(&mut self) {
        if self.started || self.ended {
            return;
        }

        if !js_truthy(&self.preopened) {
            // `res.writeHead(200, { cache-control, connection, content-type })`.
            self.heads += 1;
        }

        let pending = self.with_overrides(vec![
            ("status".into(), Value::from("in_progress")),
            ("output".into(), Value::Array(Vec::new())),
        ]);

        self.write_event(
            "response.created",
            vec![("response".into(), pending.clone())],
        );
        self.write_event("response.in_progress", vec![("response".into(), pending)]);

        let mut item = Map::new();
        item.insert("id".into(), Value::from(self.item_id.clone()));
        item.insert("type".into(), Value::from("message"));
        item.insert("role".into(), Value::from("assistant"));
        item.insert("status".into(), Value::from("in_progress"));
        item.insert("content".into(), Value::Array(Vec::new()));
        self.write_event(
            "response.output_item.added",
            vec![
                ("response_id".into(), self.response_id.clone()),
                ("output_index".into(), js::number(0.0)),
                ("item".into(), Value::Object(item)),
            ],
        );

        let mut part = Map::new();
        part.insert("type".into(), Value::from("output_text"));
        part.insert("text".into(), Value::String(String::new()));
        part.insert("annotations".into(), Value::Array(Vec::new()));
        self.write_event(
            "response.content_part.added",
            vec![
                ("response_id".into(), self.response_id.clone()),
                ("output_index".into(), js::number(0.0)),
                ("item_id".into(), Value::from(self.item_id.clone())),
                ("content_index".into(), js::number(0.0)),
                ("part".into(), Value::Object(part)),
            ],
        );

        self.started = true;
    }

    fn append(&mut self, delta: &Value) {
        if !js_truthy(delta) || self.ended {
            return;
        }

        self.ensure_started();
        self.emitted.extend_from_slice(&js_to_units(delta));
        self.write_event(
            "response.output_text.delta",
            vec![
                ("response_id".into(), self.response_id.clone()),
                ("output_index".into(), js::number(0.0)),
                ("item_id".into(), Value::from(self.item_id.clone())),
                ("content_index".into(), js::number(0.0)),
                ("delta".into(), delta.clone()),
                ("logprobs".into(), Value::Array(Vec::new())),
            ],
        );
    }

    fn append_missing_text(&mut self, final_text: &[u16]) {
        if final_text.is_empty()
            || units_eq(final_text, &self.emitted)
            || !units_start_with(final_text, &self.emitted)
        {
            return;
        }

        for chunk in split_units(&final_text[self.emitted.len()..]) {
            self.append(&js::utf16_string(&chunk));
        }
    }

    fn complete(&mut self, final_text: Option<&Value>) {
        if self.ended {
            return;
        }

        self.ensure_started();

        let final_units = match final_text {
            None => self.emitted.clone(),
            Some(v) => js_to_units(v),
        };
        self.append_missing_text(&final_units);

        if !units_start_with(&final_units, &self.emitted) {
            self.emitted = final_units;
        }

        let item = create_text_item(&js::utf16_string(&self.emitted), Some(self.item_id.clone()));
        let completed =
            self.with_overrides(vec![("output".into(), Value::Array(vec![item.clone()]))]);

        let emitted = js::utf16_string(&self.emitted);
        self.write_event(
            "response.output_text.done",
            vec![
                ("response_id".into(), self.response_id.clone()),
                ("output_index".into(), js::number(0.0)),
                ("item_id".into(), Value::from(self.item_id.clone())),
                ("content_index".into(), js::number(0.0)),
                ("text".into(), emitted.clone()),
                ("logprobs".into(), Value::Array(Vec::new())),
            ],
        );

        let part = item
            .get("content")
            .and_then(|c| c.as_array())
            .and_then(|a| a.first())
            .cloned()
            .unwrap_or(Value::Null);
        self.write_event(
            "response.content_part.done",
            vec![
                ("response_id".into(), self.response_id.clone()),
                ("output_index".into(), js::number(0.0)),
                ("item_id".into(), Value::from(self.item_id.clone())),
                ("content_index".into(), js::number(0.0)),
                ("part".into(), part),
            ],
        );
        self.write_event(
            "response.output_item.done",
            vec![
                ("response_id".into(), self.response_id.clone()),
                ("output_index".into(), js::number(0.0)),
                ("item".into(), item),
            ],
        );
        self.write_event("response.completed", vec![("response".into(), completed)]);

        self.ended = true;
        // `res.end()`.
    }

    fn fail(&mut self, message: &Value) {
        if self.ended {
            return;
        }

        self.ensure_started();

        let mut error = Map::new();
        error.insert("message".into(), message.clone());
        error.insert("type".into(), Value::from("api_error"));
        let failed = self.with_overrides(vec![
            ("status".into(), Value::from("failed")),
            ("error".into(), Value::Object(error)),
        ]);
        self.write_event("response.failed", vec![("response".into(), failed)]);

        self.ended = true;
        // `res.end()`.
    }
}

/// Port of `createTextResponseStream` (`src/openai-responses.js:126`).
pub fn create_text_response_stream(
    res: serde_json::Value,
    body: serde_json::Value,
    model: serde_json::Value,
    options: serde_json::Value,
) -> Result<serde_json::Value, String> {
    let _ = &res;

    // `const { preopened = false } = options`.
    let preopened = if options.is_null() {
        return Err("TypeError: Cannot read properties of null (reading 'preopened')".into());
    } else {
        nullish_or(&js_get(&options, "preopened"), Value::Bool(false))
    };

    let item_id = format!("msg_{}", random_uuid());
    let response = base_response(&body, &model, Vec::new());
    let response_id = js_get(&response, "id");

    let mut stream = TextResponseStream {
        response_id,
        response,
        item_id,
        preopened,
        started: false,
        emitted: Vec::new(),
        ended: false,
        sequence_number: 0,
        heads: 0,
        events: Vec::new(),
    };
    let _ = &mut stream;

    // The five closures the source returns; the recording compares their names.
    let mut out = Map::new();
    for name in ["append", "complete", "fail", "hasStarted", "getEmittedText"] {
        out.insert(name.into(), serde_json::json!({ "$function": name }));
    }
    Ok(Value::Object(out))
}
