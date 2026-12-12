//! Glue from the front door to `models-rs`: `GET /v1/models/{id}`, the Anthropic model detail
//! `src/gateway-app.js:925` answers, over the catalog the ported functions read.

use std::collections::HashMap;

use axum::extract::Request;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde_json::{Value, json};

use crate::http;

pub async fn handle(_route: &str, params: HashMap<String, String>, req: Request) -> Response {
    let headers = req.headers().clone();

    // `/v1/models/{id}` is an Anthropic request by its path alone, `src/http-utils.js:41`.
    if !http::authorized(&headers, &http::api_key()) {
        return http::authentication_error(true);
    }

    let Some(id) = params.get("id") else {
        return http::proxy(req).await;
    };
    let Ok(model) = models_rs::port::get_anthropic_model_by_id(json!(id)) else {
        return http::proxy(req).await;
    };
    if model.is_null() {
        return not_found(id);
    }

    // The original waits for the catalog before answering, `src/gateway-app.js:296`.
    let Ok(raw) = http::fetch_raw_models(&headers).await else {
        return http::proxy(req).await;
    };
    let Ok(bundle) = tabbit_bridge_core_rs::port::build_gateway_catalog_bundle(raw) else {
        return http::proxy(req).await;
    };
    let models = bundle.get("models").cloned().unwrap_or(Value::Null);
    if tabbit_bridge_core_rs::port::filter_allowed_gateway_models(models).is_err() {
        return http::proxy(req).await;
    }

    (
        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
        model.to_string(),
    )
        .into_response()
}

/// `src/gateway-app.js:299`.
fn not_found(id: &str) -> Response {
    (
        StatusCode::NOT_FOUND,
        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
        json!({
            "type": "error",
            "error": {"type": "not_found_error", "message": format!("Model '{id}' was not found.")}
        })
        .to_string(),
    )
        .into_response()
}
