//! JS bindings for `src/tabbit-bridge-core.js`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use napi_derive::napi;

pub mod js;
pub mod port;
pub mod wire;

#[allow(unused_imports)]
use serde_json::Value;

/// mimalloc: faster than the system allocator per call, and batches on all cores do not
/// serialize on it.
#[cfg(feature = "global-allocator")]
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

pub mod utf16;

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_string())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "unknown panic".into())
}

#[allow(dead_code)]
fn run<T>(f: impl FnOnce() -> Result<T, String>) -> napi::Result<T> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)) {
        Ok(result) => result.map_err(napi::Error::from_reason),
        Err(payload) => Err(napi::Error::from_reason(format!(
            "Rust panic: {}",
            panic_message(&*payload)
        ))),
    }
}

/// `isGatewayModelAllowed`.
#[napi(js_name = "isGatewayModelAllowed")]
pub fn is_gateway_model_allowed(model_id: String) -> napi::Result<String> {
    crate::run(move || {
        let model_id = crate::js::from_json(&model_id)?;
        let out = port::is_gateway_model_allowed(model_id)?;
        crate::js::to_json(&out)
    })
}

/// `filterAllowedGatewayModels`.
#[napi(js_name = "filterAllowedGatewayModels")]
pub fn filter_allowed_gateway_models(models: String) -> napi::Result<String> {
    crate::run(move || {
        let models = crate::js::from_json(&models)?;
        let out = port::filter_allowed_gateway_models(models)?;
        crate::js::to_json(&out)
    })
}

/// `normalizeRequestedModelId`.
#[napi(js_name = "normalizeRequestedModelId")]
pub fn normalize_requested_model_id(requested_model: String) -> napi::Result<String> {
    crate::run(move || {
        let requested_model = crate::js::from_json(&requested_model)?;
        let out = port::normalize_requested_model_id(requested_model)?;
        crate::js::to_json(&out)
    })
}

/// `toGatewayModelId`.
#[napi(js_name = "toGatewayModelId")]
pub fn to_gateway_model_id(display_name: String) -> napi::Result<String> {
    crate::run(move || {
        let display_name = crate::js::from_json(&display_name)?;
        let out = port::to_gateway_model_id(display_name)?;
        crate::js::to_json(&out)
    })
}

/// `buildGatewayCatalogBundle`.
#[napi(js_name = "buildGatewayCatalogBundle")]
pub fn build_gateway_catalog_bundle(raw_models: String) -> napi::Result<String> {
    crate::run(move || {
        let raw_models = crate::js::from_json(&raw_models)?;
        let out = port::build_gateway_catalog_bundle(raw_models)?;
        crate::js::to_json(&out)
    })
}

/// `priorityRouteAttempts`.
#[napi(js_name = "priorityRouteAttempts")]
pub fn priority_route_attempts(catalog_bundle: String) -> napi::Result<String> {
    crate::run(move || {
        let catalog_bundle = crate::js::from_json(&catalog_bundle)?;
        let out = port::priority_route_attempts(catalog_bundle)?;
        crate::js::to_json(&out)
    })
}

/// `classifyAttemptFailure`.
#[napi(js_name = "classifyAttemptFailure")]
pub fn classify_attempt_failure(result: String) -> napi::Result<String> {
    crate::run(move || {
        let result = crate::js::from_json(&result)?;
        let out = port::classify_attempt_failure(result)?;
        crate::js::to_json(&out)
    })
}

// ---- the binary wire ------------------------------------------------------------------------

type WireBuffers = (
    napi::bindgen_prelude::Uint8Array,
    napi::bindgen_prelude::Uint8Array,
    napi::bindgen_prelude::Uint32Array,
);

thread_local! {
    static WIRE: std::cell::RefCell<Option<WireBuffers>> = const { std::cell::RefCell::new(None) };
    static PENDING: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    static SCRATCH: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Registers the argument, result and argument-length buffers `index.cjs` uses.
#[napi(js_name = "rustAnythingWireInit")]
pub fn rust_anything_wire_init(
    input: napi::bindgen_prelude::Uint8Array,
    output: napi::bindgen_prelude::Uint8Array,
    mut len: napi::bindgen_prelude::Uint32Array,
) {
    WIRE.with(|w| {
        let mut w = w.borrow_mut();
        if let Some((_, _, old)) = w.as_mut() {
            // SAFETY: the call is synchronous; JS does not touch `wLen` until it returns.
            let old = unsafe { old.as_mut() };
            if let Some(owner) = old.get_mut(1) {
                *owner = 0;
            }
        }
        // SAFETY: the call is synchronous; JS does not touch `wLen` until it returns.
        if let Some(owner) = unsafe { len.as_mut() }.get_mut(1) {
            *owner = 1;
        }
        *w = Some((input, output, len));
    });
}

/// Copies a result that did not fit into the (now larger) result buffer.
#[napi(js_name = "rustAnythingWireFlush")]
pub fn rust_anything_wire_flush() -> f64 {
    let bytes = PENDING.with(|p| std::mem::take(&mut *p.borrow_mut()));
    WIRE.with(|w| {
        let mut w = w.borrow_mut();
        let Some((_, output, _)) = w.as_mut() else {
            return -1.0;
        };
        // SAFETY: the call is synchronous; JS does not touch `output` until it returns.
        let out = unsafe { output.as_mut() };
        let n = bytes.len().min(out.len());
        out[..n].copy_from_slice(&bytes[..n]);
        n as f64
    })
}

/// Reads the argument bytes (`wLen[0]` of them), runs `f`, and writes its result; a negative
/// return is the size of a result that did not fit, kept for `rustAnythingWireFlush`.
fn wire_io(
    f: impl FnOnce(&mut wire::Reader, &mut wire::Writer) -> Result<(), String>,
) -> napi::Result<f64> {
    WIRE.with(|cell| {
        let mut guard = cell.borrow_mut();
        let Some((input, output, len)) = guard.as_mut() else {
            return Err(napi::Error::from_reason(
                "rust-anything: the wire buffers are not registered",
            ));
        };
        let len = (len.first().copied().unwrap_or(0) as usize).min(input.len());
        let mut w = wire::Writer(SCRATCH.with(|s| std::mem::take(&mut *s.borrow_mut())));
        w.0.clear();
        let result = run(|| f(&mut wire::Reader::new(&input[..len]), &mut w));
        let keep = |w: wire::Writer| SCRATCH.with(|s| *s.borrow_mut() = w.0);
        match result {
            // A result of another shape than the TS type: JS runs the call through JSON.
            Err(e) if e.reason.starts_with(wire::MISMATCH) => {
                keep(w);
                return Ok(f64::NAN);
            }
            Err(e) => {
                keep(w);
                let mut m = wire::Writer::default();
                m.string16(&e.reason);
                // SAFETY: the call is synchronous; JS does not touch `output` until it returns.
                let out = unsafe { output.as_mut() };
                if m.0.len() > out.len() {
                    return Err(e);
                }
                out[..m.0.len()].copy_from_slice(&m.0);
                return Ok(f64::INFINITY);
            }
            Ok(()) => {}
        }
        // SAFETY: the call is synchronous; JS does not touch `output` until it returns.
        let out = unsafe { output.as_mut() };
        let n = w.0.len();
        if n > out.len() {
            PENDING.with(|p| *p.borrow_mut() = w.0);
            return Ok(-(n as f64));
        }
        out[..n].copy_from_slice(&w.0);
        keep(w);
        Ok(n as f64)
    })
}

static S_IS_GATEWAY_MODEL_ALLOWED_0: wire::Schema = wire::Schema::Dyn;
static S_IS_GATEWAY_MODEL_ALLOWED_OUT: wire::Schema = wire::Schema::Dyn;

/// `isGatewayModelAllowed` over the binary wire.
#[napi(js_name = "isGatewayModelAllowedWire")]
pub fn is_gateway_model_allowed_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let model_id: serde_json::Value = wire::read_value(r, &S_IS_GATEWAY_MODEL_ALLOWED_0)?;
        let out = &port::is_gateway_model_allowed(model_id)?;
        wire::write_value(w, out, &S_IS_GATEWAY_MODEL_ALLOWED_OUT)?;
        Ok(())
    })
}

static S_FILTER_ALLOWED_GATEWAY_MODELS_0: wire::Schema = wire::Schema::Dyn;
static S_FILTER_ALLOWED_GATEWAY_MODELS_OUT: wire::Schema = wire::Schema::Dyn;

/// `filterAllowedGatewayModels` over the binary wire.
#[napi(js_name = "filterAllowedGatewayModelsWire")]
pub fn filter_allowed_gateway_models_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let models: serde_json::Value = wire::read_value(r, &S_FILTER_ALLOWED_GATEWAY_MODELS_0)?;
        let out = &port::filter_allowed_gateway_models(models)?;
        wire::write_value(w, out, &S_FILTER_ALLOWED_GATEWAY_MODELS_OUT)?;
        Ok(())
    })
}

static S_NORMALIZE_REQUESTED_MODEL_ID_0: wire::Schema = wire::Schema::Dyn;
static S_NORMALIZE_REQUESTED_MODEL_ID_OUT: wire::Schema = wire::Schema::Dyn;

/// `normalizeRequestedModelId` over the binary wire.
#[napi(js_name = "normalizeRequestedModelIdWire")]
pub fn normalize_requested_model_id_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let requested_model: serde_json::Value =
            wire::read_value(r, &S_NORMALIZE_REQUESTED_MODEL_ID_0)?;
        let out = &port::normalize_requested_model_id(requested_model)?;
        wire::write_value(w, out, &S_NORMALIZE_REQUESTED_MODEL_ID_OUT)?;
        Ok(())
    })
}

static S_TO_GATEWAY_MODEL_ID_0: wire::Schema = wire::Schema::Dyn;
static S_TO_GATEWAY_MODEL_ID_OUT: wire::Schema = wire::Schema::Dyn;

/// `toGatewayModelId` over the binary wire.
#[napi(js_name = "toGatewayModelIdWire")]
pub fn to_gateway_model_id_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let display_name: serde_json::Value = wire::read_value(r, &S_TO_GATEWAY_MODEL_ID_0)?;
        let out = &port::to_gateway_model_id(display_name)?;
        wire::write_value(w, out, &S_TO_GATEWAY_MODEL_ID_OUT)?;
        Ok(())
    })
}

static S_BUILD_GATEWAY_CATALOG_BUNDLE_0: wire::Schema = wire::Schema::Dyn;
static S_BUILD_GATEWAY_CATALOG_BUNDLE_OUT: wire::Schema = wire::Schema::Dyn;

/// `buildGatewayCatalogBundle` over the binary wire.
#[napi(js_name = "buildGatewayCatalogBundleWire")]
pub fn build_gateway_catalog_bundle_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let raw_models: serde_json::Value = wire::read_value(r, &S_BUILD_GATEWAY_CATALOG_BUNDLE_0)?;
        let out = &port::build_gateway_catalog_bundle(raw_models)?;
        wire::write_value(w, out, &S_BUILD_GATEWAY_CATALOG_BUNDLE_OUT)?;
        Ok(())
    })
}

static S_PRIORITY_ROUTE_ATTEMPTS_0: wire::Schema = wire::Schema::Dyn;
static S_PRIORITY_ROUTE_ATTEMPTS_OUT: wire::Schema = wire::Schema::Dyn;

/// `priorityRouteAttempts` over the binary wire.
#[napi(js_name = "priorityRouteAttemptsWire")]
pub fn priority_route_attempts_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let catalog_bundle: serde_json::Value = wire::read_value(r, &S_PRIORITY_ROUTE_ATTEMPTS_0)?;
        let out = &port::priority_route_attempts(catalog_bundle)?;
        wire::write_value(w, out, &S_PRIORITY_ROUTE_ATTEMPTS_OUT)?;
        Ok(())
    })
}

static S_CLASSIFY_ATTEMPT_FAILURE_0: wire::Schema = wire::Schema::Dyn;
static S_CLASSIFY_ATTEMPT_FAILURE_OUT: wire::Schema = wire::Schema::Dyn;

/// `classifyAttemptFailure` over the binary wire.
#[napi(js_name = "classifyAttemptFailureWire")]
pub fn classify_attempt_failure_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let result: serde_json::Value = wire::read_value(r, &S_CLASSIFY_ATTEMPT_FAILURE_0)?;
        let out = &port::classify_attempt_failure(result)?;
        wire::write_value(w, out, &S_CLASSIFY_ATTEMPT_FAILURE_OUT)?;
        Ok(())
    })
}
