//! Glue from the front door to `tabbit-bridge-core-rs`: `GET /v1/models` answered by the ported
//! catalog functions, over the raw catalog the original serves, mapped by `models-rs`.

use std::collections::HashMap;

use axum::extract::Request;
use axum::http::header;
use axum::response::{IntoResponse, Response};
use serde_json::Value;

use crate::http;

pub async fn handle(_route: &str, _params: HashMap<String, String>, req: Request) -> Response {
    let path = req.uri().path().to_string();
    let headers = req.headers().clone();
    let anthropic = http::anthropic_request(&headers, &path);

    let api_key = http::api_key();
    if !http::authorized(&headers, &api_key) {
        return http::authentication_error(anthropic);
    }

    let Ok(raw) = http::fetch_raw_models(&headers).await else {
        return http::proxy(req).await;
    };
    let Ok(bundle) = tabbit_bridge_core_rs::port::build_gateway_catalog_bundle(raw) else {
        return http::proxy(req).await;
    };
    let models = bundle.get("models").cloned().unwrap_or(Value::Null);
    let Ok(filtered) = tabbit_bridge_core_rs::port::filter_allowed_gateway_models(models) else {
        return http::proxy(req).await;
    };
    let Some(models) = filtered.as_array() else {
        return http::proxy(req).await;
    };

    let mapped = if anthropic {
        models_rs::port::map_gateway_models_to_anthropic(Value::Array(models.clone()))
    } else {
        models_rs::port::map_gateway_models_to_open_ai(Value::Array(models.clone()))
    };
    let Ok(mapped) = mapped else {
        return http::proxy(req).await;
    };

    (
        [(header::CONTENT_TYPE, "application/json; charset=utf-8")],
        mapped.to_string(),
    )
        .into_response()
}
