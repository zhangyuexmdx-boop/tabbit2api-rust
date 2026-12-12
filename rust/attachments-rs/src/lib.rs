//! JS bindings for `src/attachments.js`: generated from the signatures in `port.rs` by rust-anything.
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

#[allow(dead_code)]
async fn run_async<T>(f: impl std::future::Future<Output = Result<T, String>>) -> napi::Result<T> {
    use futures::FutureExt as _;
    match std::panic::AssertUnwindSafe(f).catch_unwind().await {
        Ok(result) => result.map_err(napi::Error::from_reason),
        Err(payload) => Err(napi::Error::from_reason(format!(
            "Rust panic: {}",
            panic_message(&*payload)
        ))),
    }
}

/// `normalizeAttachmentCandidate`.
#[napi(js_name = "normalizeAttachmentCandidate")]
pub fn normalize_attachment_candidate(candidate: String) -> napi::Result<String> {
    crate::run(move || {
        let candidate = crate::js::from_json(&candidate)?;
        let out = port::normalize_attachment_candidate(candidate)?;
        crate::js::to_json(&out)
    })
}

/// `normalizeOpenAiAttachmentPart`.
#[napi(js_name = "normalizeOpenAiAttachmentPart")]
pub fn normalize_open_ai_attachment_part(part: String) -> napi::Result<String> {
    crate::run(move || {
        let part = crate::js::from_json(&part)?;
        let out = port::normalize_open_ai_attachment_part(part)?;
        crate::js::to_json(&out)
    })
}

/// `isOpenAiAttachmentPart`.
#[napi(js_name = "isOpenAiAttachmentPart")]
pub fn is_open_ai_attachment_part(part: String) -> napi::Result<String> {
    crate::run(move || {
        let part = crate::js::from_json(&part)?;
        let out = port::is_open_ai_attachment_part(part)?;
        crate::js::to_json(&out)
    })
}

/// `normalizeChatAttachmentPart`.
#[napi(js_name = "normalizeChatAttachmentPart")]
pub fn normalize_chat_attachment_part(part: String) -> napi::Result<String> {
    crate::run(move || {
        let part = crate::js::from_json(&part)?;
        let out = port::normalize_chat_attachment_part(part)?;
        crate::js::to_json(&out)
    })
}

/// `normalizeAnthropicAttachmentBlock`.
#[napi(js_name = "normalizeAnthropicAttachmentBlock")]
pub fn normalize_anthropic_attachment_block(block: String) -> napi::Result<String> {
    crate::run(move || {
        let block = crate::js::from_json(&block)?;
        let out = port::normalize_anthropic_attachment_block(block)?;
        crate::js::to_json(&out)
    })
}

/// `collectOpenAiAttachments`.
#[napi(js_name = "collectOpenAiAttachments")]
pub fn collect_open_ai_attachments(value: String) -> napi::Result<String> {
    crate::run(move || {
        let value = crate::js::from_json(&value)?;
        let out = port::collect_open_ai_attachments(value)?;
        crate::js::to_json(&out)
    })
}

/// `collectChatAttachments`.
#[napi(js_name = "collectChatAttachments")]
pub fn collect_chat_attachments(messages: String) -> napi::Result<String> {
    crate::run(move || {
        let messages = crate::js::from_json(&messages)?;
        let out = port::collect_chat_attachments(messages)?;
        crate::js::to_json(&out)
    })
}

/// `collectAnthropicAttachments`.
#[napi(js_name = "collectAnthropicAttachments")]
pub fn collect_anthropic_attachments(messages: String) -> napi::Result<String> {
    crate::run(move || {
        let messages = crate::js::from_json(&messages)?;
        let out = port::collect_anthropic_attachments(messages)?;
        crate::js::to_json(&out)
    })
}

/// `isAnthropicAttachmentBlock`.
#[napi(js_name = "isAnthropicAttachmentBlock")]
pub fn is_anthropic_attachment_block(block: String) -> napi::Result<String> {
    crate::run(move || {
        let block = crate::js::from_json(&block)?;
        let out = port::is_anthropic_attachment_block(block)?;
        crate::js::to_json(&out)
    })
}

/// `validateAttachmentSet`.
#[napi(js_name = "validateAttachmentSet")]
pub fn validate_attachment_set(attachments: String) -> napi::Result<String> {
    crate::run(move || {
        let attachments = crate::js::from_json(&attachments)?;
        let out = port::validate_attachment_set(attachments)?;
        crate::js::to_json(&out)
    })
}

/// `materializeAttachmentsForUpload`.
#[napi(js_name = "materializeAttachmentsForUpload")]
pub async fn materialize_attachments_for_upload(
    attachments: String,
    arg1: String,
) -> napi::Result<String> {
    crate::run_async(async move {
        let attachments = crate::js::from_json(&attachments)?;
        let arg1 = crate::js::from_json(&arg1)?;
        let out = port::materialize_attachments_for_upload(attachments, arg1).await?;
        crate::js::to_json(&out)
    })
    .await
}

/// `summarizeAttachmentsForPrompt`.
#[napi(js_name = "summarizeAttachmentsForPrompt")]
pub fn summarize_attachments_for_prompt(attachments: String) -> napi::Result<String> {
    crate::run(move || {
        let attachments = crate::js::from_json(&attachments)?;
        let out = port::summarize_attachments_for_prompt(attachments)?;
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

static S_NORMALIZE_ATTACHMENT_CANDIDATE_0: wire::Schema = wire::Schema::Dyn;
static S_NORMALIZE_ATTACHMENT_CANDIDATE_OUT: wire::Schema = wire::Schema::Dyn;

/// `normalizeAttachmentCandidate` over the binary wire.
#[napi(js_name = "normalizeAttachmentCandidateWire")]
pub fn normalize_attachment_candidate_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let candidate: serde_json::Value =
            wire::read_value(r, &S_NORMALIZE_ATTACHMENT_CANDIDATE_0)?;
        let out = &port::normalize_attachment_candidate(candidate)?;
        wire::write_value(w, out, &S_NORMALIZE_ATTACHMENT_CANDIDATE_OUT)?;
        Ok(())
    })
}

static S_NORMALIZE_OPEN_AI_ATTACHMENT_PART_0: wire::Schema = wire::Schema::Dyn;
static S_NORMALIZE_OPEN_AI_ATTACHMENT_PART_OUT: wire::Schema = wire::Schema::Dyn;

/// `normalizeOpenAiAttachmentPart` over the binary wire.
#[napi(js_name = "normalizeOpenAiAttachmentPartWire")]
pub fn normalize_open_ai_attachment_part_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let part: serde_json::Value = wire::read_value(r, &S_NORMALIZE_OPEN_AI_ATTACHMENT_PART_0)?;
        let out = &port::normalize_open_ai_attachment_part(part)?;
        wire::write_value(w, out, &S_NORMALIZE_OPEN_AI_ATTACHMENT_PART_OUT)?;
        Ok(())
    })
}

static S_IS_OPEN_AI_ATTACHMENT_PART_0: wire::Schema = wire::Schema::Dyn;
static S_IS_OPEN_AI_ATTACHMENT_PART_OUT: wire::Schema = wire::Schema::Dyn;

/// `isOpenAiAttachmentPart` over the binary wire.
#[napi(js_name = "isOpenAiAttachmentPartWire")]
pub fn is_open_ai_attachment_part_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let part: serde_json::Value = wire::read_value(r, &S_IS_OPEN_AI_ATTACHMENT_PART_0)?;
        let out = &port::is_open_ai_attachment_part(part)?;
        wire::write_value(w, out, &S_IS_OPEN_AI_ATTACHMENT_PART_OUT)?;
        Ok(())
    })
}

static S_NORMALIZE_CHAT_ATTACHMENT_PART_0: wire::Schema = wire::Schema::Dyn;
static S_NORMALIZE_CHAT_ATTACHMENT_PART_OUT: wire::Schema = wire::Schema::Dyn;

/// `normalizeChatAttachmentPart` over the binary wire.
#[napi(js_name = "normalizeChatAttachmentPartWire")]
pub fn normalize_chat_attachment_part_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let part: serde_json::Value = wire::read_value(r, &S_NORMALIZE_CHAT_ATTACHMENT_PART_0)?;
        let out = &port::normalize_chat_attachment_part(part)?;
        wire::write_value(w, out, &S_NORMALIZE_CHAT_ATTACHMENT_PART_OUT)?;
        Ok(())
    })
}

static S_NORMALIZE_ANTHROPIC_ATTACHMENT_BLOCK_0: wire::Schema = wire::Schema::Dyn;
static S_NORMALIZE_ANTHROPIC_ATTACHMENT_BLOCK_OUT: wire::Schema = wire::Schema::Dyn;

/// `normalizeAnthropicAttachmentBlock` over the binary wire.
#[napi(js_name = "normalizeAnthropicAttachmentBlockWire")]
pub fn normalize_anthropic_attachment_block_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let block: serde_json::Value =
            wire::read_value(r, &S_NORMALIZE_ANTHROPIC_ATTACHMENT_BLOCK_0)?;
        let out = &port::normalize_anthropic_attachment_block(block)?;
        wire::write_value(w, out, &S_NORMALIZE_ANTHROPIC_ATTACHMENT_BLOCK_OUT)?;
        Ok(())
    })
}

static S_COLLECT_OPEN_AI_ATTACHMENTS_0: wire::Schema = wire::Schema::Dyn;
static S_COLLECT_OPEN_AI_ATTACHMENTS_OUT: wire::Schema = wire::Schema::Dyn;

/// `collectOpenAiAttachments` over the binary wire.
#[napi(js_name = "collectOpenAiAttachmentsWire")]
pub fn collect_open_ai_attachments_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let value: serde_json::Value = wire::read_value(r, &S_COLLECT_OPEN_AI_ATTACHMENTS_0)?;
        let out = &port::collect_open_ai_attachments(value)?;
        wire::write_value(w, out, &S_COLLECT_OPEN_AI_ATTACHMENTS_OUT)?;
        Ok(())
    })
}

static S_COLLECT_CHAT_ATTACHMENTS_0: wire::Schema = wire::Schema::Dyn;
static S_COLLECT_CHAT_ATTACHMENTS_OUT: wire::Schema = wire::Schema::Dyn;

/// `collectChatAttachments` over the binary wire.
#[napi(js_name = "collectChatAttachmentsWire")]
pub fn collect_chat_attachments_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let messages: serde_json::Value = wire::read_value(r, &S_COLLECT_CHAT_ATTACHMENTS_0)?;
        let out = &port::collect_chat_attachments(messages)?;
        wire::write_value(w, out, &S_COLLECT_CHAT_ATTACHMENTS_OUT)?;
        Ok(())
    })
}

static S_COLLECT_ANTHROPIC_ATTACHMENTS_0: wire::Schema = wire::Schema::Dyn;
static S_COLLECT_ANTHROPIC_ATTACHMENTS_OUT: wire::Schema = wire::Schema::Dyn;

/// `collectAnthropicAttachments` over the binary wire.
#[napi(js_name = "collectAnthropicAttachmentsWire")]
pub fn collect_anthropic_attachments_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let messages: serde_json::Value = wire::read_value(r, &S_COLLECT_ANTHROPIC_ATTACHMENTS_0)?;
        let out = &port::collect_anthropic_attachments(messages)?;
        wire::write_value(w, out, &S_COLLECT_ANTHROPIC_ATTACHMENTS_OUT)?;
        Ok(())
    })
}

static S_IS_ANTHROPIC_ATTACHMENT_BLOCK_0: wire::Schema = wire::Schema::Dyn;
static S_IS_ANTHROPIC_ATTACHMENT_BLOCK_OUT: wire::Schema = wire::Schema::Dyn;

/// `isAnthropicAttachmentBlock` over the binary wire.
#[napi(js_name = "isAnthropicAttachmentBlockWire")]
pub fn is_anthropic_attachment_block_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let block: serde_json::Value = wire::read_value(r, &S_IS_ANTHROPIC_ATTACHMENT_BLOCK_0)?;
        let out = &port::is_anthropic_attachment_block(block)?;
        wire::write_value(w, out, &S_IS_ANTHROPIC_ATTACHMENT_BLOCK_OUT)?;
        Ok(())
    })
}

static S_VALIDATE_ATTACHMENT_SET_0: wire::Schema = wire::Schema::Dyn;
static S_VALIDATE_ATTACHMENT_SET_OUT: wire::Schema = wire::Schema::Dyn;

/// `validateAttachmentSet` over the binary wire.
#[napi(js_name = "validateAttachmentSetWire")]
pub fn validate_attachment_set_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let attachments: serde_json::Value = wire::read_value(r, &S_VALIDATE_ATTACHMENT_SET_0)?;
        let out = &port::validate_attachment_set(attachments)?;
        wire::write_value(w, out, &S_VALIDATE_ATTACHMENT_SET_OUT)?;
        Ok(())
    })
}

static S_SUMMARIZE_ATTACHMENTS_FOR_PROMPT_0: wire::Schema = wire::Schema::Dyn;
static S_SUMMARIZE_ATTACHMENTS_FOR_PROMPT_OUT: wire::Schema = wire::Schema::Dyn;

/// `summarizeAttachmentsForPrompt` over the binary wire.
#[napi(js_name = "summarizeAttachmentsForPromptWire")]
pub fn summarize_attachments_for_prompt_wire() -> napi::Result<f64> {
    wire_io(|r, w| {
        let attachments: serde_json::Value =
            wire::read_value(r, &S_SUMMARIZE_ATTACHMENTS_FOR_PROMPT_0)?;
        let out = &port::summarize_attachments_for_prompt(attachments)?;
        wire::write_value(w, out, &S_SUMMARIZE_ATTACHMENTS_FOR_PROMPT_OUT)?;
        Ok(())
    })
}
