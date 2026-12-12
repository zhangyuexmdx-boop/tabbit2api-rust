//! The Rust port of `src/models.js`.

#![forbid(unsafe_code)]

use std::sync::OnceLock;

use serde_json::{Value, json};

const PRIORITY_ID: &str = "tabbit/priority";
const PRIORITY_DISPLAY_NAME: &str = "Tabbit Priority";

/// A value built once and cloned per call, which is what the original's literals cost. Every
/// cached value owns its own lock: a shared cache would hand out whichever value came first.
macro_rules! cached_value {
    ($name:ident: $build:expr) => {
        fn $name() -> &'static Value {
            static VALUE: OnceLock<Value> = OnceLock::new();
            VALUE.get_or_init(|| $build)
        }
    };
}

/// Port of `resolveAnthropicModelAlias` (`src/models.js:13`).
pub fn resolve_anthropic_model_alias(model: Value) -> Result<Value, String> {
    Ok(match &model {
        Value::String(text) if text.trim() == PRIORITY_ID => priority_alias().clone(),
        _ => Value::Null,
    })
}

/// Port of `normalizeAnthropicRequestedModel` (`src/models.js:21`).
pub fn normalize_anthropic_requested_model(model: Value) -> Result<Value, String> {
    let priority = resolve_anthropic_model_alias(model.clone())?;
    Ok(match priority {
        Value::Object(_) => Value::String(PRIORITY_ID.into()),
        _ => model,
    })
}

// `anthropicModelFromAlias` (`src/models.js:26`).
cached_value!(anthropic_model_from_alias: json!({
    "type": "model",
    "id": PRIORITY_ID,
    "display_name": PRIORITY_DISPLAY_NAME,
    "created_at": "2025-01-01T00:00:00Z",
}));

cached_value!(priority_alias: json!({
    "id": PRIORITY_ID,
    "displayName": PRIORITY_DISPLAY_NAME,
    "gatewayModelId": PRIORITY_ID,
}));

/// Port of `mapGatewayModelsToOpenAi` (`src/models.js:35`).
pub fn map_gateway_models_to_open_ai(models: Value) -> Result<Value, String> {
    let Some(items) = models.as_array() else {
        return Err(not_callable(&models, "map"));
    };

    let mut data = Vec::with_capacity(items.len());
    for model in items {
        data.push(open_ai_model(model)?);
    }

    Ok(json!({"object": "list", "data": data}))
}

/// `model.id` on a value that is `null` or `undefined`.
fn open_ai_model(model: &Value) -> Result<Value, String> {
    match model {
        Value::Null => {
            return Err("TypeError: Cannot read properties of null (reading 'id')".into());
        }
        value if is_undefined(value) => {
            return Err("TypeError: Cannot read properties of undefined (reading 'id')".into());
        }
        _ => {}
    }

    let id = undefined_or(property(model, "id"));
    let display_name = or_undefined(
        property(model, "tabbit_display_name"),
        property(model, "displayName"),
    );
    let selected_model = or_null(property(model, "selectedModel"));
    let model_access_type = or_null(property(model, "model_access_type"));
    let priority_group = or_null(property(model, "priority_group"));
    let priority_rank = or_null(property(model, "priority_rank"));

    let mut model_object = serde_json::Map::with_capacity(13);
    model_object.insert("id".into(), id.clone());
    model_object.insert("object".into(), Value::String("model".into()));
    model_object.insert("created".into(), Value::from(0));
    model_object.insert("owned_by".into(), Value::String("tabbit".into()));
    model_object.insert("tabbit_display_name".into(), display_name.clone());
    model_object.insert("tabbit_selected_model".into(), selected_model.clone());
    model_object.insert(
        "supports_images".into(),
        Value::Bool(bool_of(model, "supports_images")),
    );
    model_object.insert(
        "supports_tools".into(),
        Value::Bool(bool_of(model, "supports_tools")),
    );
    model_object.insert(
        "support_thinking".into(),
        Value::Bool(bool_of(model, "support_thinking")),
    );
    model_object.insert("model_access_type".into(), model_access_type.clone());
    model_object.insert("priority_group".into(), priority_group.clone());
    model_object.insert("priority_rank".into(), priority_rank.clone());
    model_object.insert(
        "available_in_tabbit_catalog".into(),
        Value::Bool(bool_of(model, "available_in_tabbit_catalog")),
    );

    Ok(Value::Object(model_object))
}

/// Port of `mapGatewayModelsToAnthropic` (`src/models.js:56`).
pub fn map_gateway_models_to_anthropic(_models: Value) -> Result<Value, String> {
    let _ = &_models;
    Ok(anthropic_listing().clone())
}

cached_value!(anthropic_listing: json!({
    "data": [anthropic_model_from_alias().clone()],
    "has_more": false,
    "first_id": PRIORITY_ID,
    "last_id": PRIORITY_ID,
}));

/// Port of `getAnthropicModelById` (`src/models.js:66`).
pub fn get_anthropic_model_by_id(model_id: Value) -> Result<Value, String> {
    let priority = resolve_anthropic_model_alias(model_id)?;
    Ok(match priority {
        Value::Object(_) => anthropic_model_from_alias().clone(),
        _ => Value::Null,
    })
}

/// `property` on an object; a missing read is `undefined`, which travels as the marker.
fn property<'a>(model: &'a Value, name: &str) -> Option<&'a Value> {
    match model {
        Value::Object(object) => object.get(name),
        _ => None,
    }
}

cached_value!(null_value: Value::Null);

cached_value!(undefined_marker: json!({"$undefined": true}));

/// `left || right`, where a missing read is `undefined`.
fn or_undefined<'a>(left: Option<&'a Value>, right: Option<&'a Value>) -> &'a Value {
    match left {
        Some(value) if js_truthy(value) => value,
        _ => undefined_or(right),
    }
}

/// A missing read as `undefined`.
fn undefined_or(value: Option<&Value>) -> &Value {
    match value {
        Some(value) => value,
        None => undefined_marker(),
    }
}

/// `left || null`.
fn or_null(left: Option<&Value>) -> &Value {
    match left {
        Some(value) if js_truthy(value) => value,
        _ => null_value(),
    }
}

/// `Boolean(model[name])`, where a missing read is `undefined`.
fn bool_of(model: &Value, name: &str) -> bool {
    match property(model, name) {
        Some(value) => js_truthy(value),
        None => false,
    }
}

fn is_undefined(value: &Value) -> bool {
    matches!(value, Value::Object(object) if object.len() == 1 && object.get("$undefined") == Some(&json!(true)))
}

fn js_truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(flag) => *flag,
        value if is_undefined(value) => false,
        Value::Number(number) => number
            .as_f64()
            .is_some_and(|value| value != 0.0 && !value.is_nan()),
        Value::String(text) => !text.is_empty(),
        _ => true,
    }
}

/// The `TypeError` the source raises when `models` has no `map`.
fn not_callable(models: &Value, name: &str) -> String {
    match models {
        Value::Null => format!("TypeError: Cannot read properties of null (reading '{name}')"),
        value if is_undefined(value) => {
            format!("TypeError: Cannot read properties of undefined (reading '{name}')")
        }
        _ => format!("TypeError: models.{name} is not a function"),
    }
}
