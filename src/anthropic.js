// >>> rust-anything: anthropic-rs is on. `rust-anything disable ../rust/anthropic-rs` removes this block.
// @ts-ignore
const __rustAnything_anthropic_rs = ((p) => p && p.env.RUST_ANYTHING_MODE !== 'old' && p.env.RUST_ANYTHING_UNIT_ANTHROPIC !== 'original' && (() => { try { const m = p.getBuiltinModule('node:module'); const at = p.getBuiltinModule('node:path').join(import.meta.dirname, "../rust/anthropic-rs/index.cjs"); return m.createRequire(at)(at) } catch (e) { if (p.env.RUST_ANYTHING_MODE === 'new') throw e } })())(globalThis.process)
// @ts-ignore
if (__rustAnything_anthropic_rs) { normalizeAnthropicRequest = __rustAnything_anthropic_rs.normalizeAnthropicRequest; buildAnthropicResponse = __rustAnything_anthropic_rs.buildAnthropicResponse }
// <<< rust-anything: anthropic-rs
import crypto from "node:crypto";
import { countTokens } from "@anthropic-ai/tokenizer";
import {
  normalizeAnthropicRequest as normalizeAnthropicRequestCore,
  buildStructuredPrompt,
} from "./session-core.js";
import { safeWrite } from "./http-utils.js";

function randomId(prefix) {
  return `${prefix}_${crypto.randomUUID().replaceAll("-", "")}`;
}

function chunkString(text, maxLength = 160) {
  const characters = Array.from(text);
  const chunks = [];
  for (let index = 0; index < characters.length; index += maxLength) {
    chunks.push(characters.slice(index, index + maxLength).join(""));
  }
  return chunks;
}

function blockToAnthropic(block) {
  if (block.type === "text") {
    return {
      type: "text",
      text: block.text,
    };
  }

  if (block.type === "tool_use") {
    return {
      type: "tool_use",
      id: block.id,
      name: block.name,
      input: block.input,
    };
  }

  if (block.type === "server_tool_use") {
    return {
      type: "server_tool_use",
      id: block.id,
      name: block.name,
      input: block.input,
    };
  }

  if (block.type === "server_tool_result") {
    return {
      type: block.result_type,
      tool_use_id: block.tool_use_id,
      is_error: Boolean(block.is_error),
      content: block.content,
      ...block.extra,
    };
  }

  return {
    type: "text",
    text: JSON.stringify(block),
  };
}

function responseUsage(usageEstimate = {}) {
  const server = usageEstimate.server_tool_use || {};
  return {
    input_tokens: usageEstimate.input_tokens || 0,
    output_tokens: usageEstimate.output_tokens || 0,
    cache_creation_input_tokens: null,
    cache_read_input_tokens: null,
    server_tool_use: {
      web_search_requests: server.web_search_requests || 0,
      web_fetch_requests: server.web_fetch_requests || 0,
    },
  };
}

export function normalizeAnthropicRequest(body, helpers) {
  return normalizeAnthropicRequestCore(body, helpers);
}

export function countAnthropicTokens(normalizedRequest) {
  return {
    input_tokens: countTokens(buildStructuredPrompt(normalizedRequest)),
  };
}

export function buildAnthropicResponse(normalizedRequest, sessionResult) {
  return {
    id: randomId("msg"),
    type: "message",
    role: "assistant",
    model: normalizedRequest.publicModel || normalizedRequest.requestedModel,
    content: sessionResult.contentBlocks.map(blockToAnthropic),
    stop_reason: sessionResult.stopReason,
    stop_sequence: null,
    usage: responseUsage(sessionResult.usageEstimate),
  };
}

function writeSseEvent(res, event, data) {
  safeWrite(res, `event: ${event}\n`);
  safeWrite(res, `data: ${JSON.stringify(data)}\n\n`);
}

function contentBlockStartShape(block) {
  if (block.type === "text") {
    return {
      type: "text",
      text: "",
    };
  }

  if (block.type === "tool_use" || block.type === "server_tool_use") {
    return {
      type: block.type,
      id: block.id,
      name: block.name,
      input: {},
    };
  }

  return block;
}

export function streamAnthropicResponse(res, response, options = {}) {
  const { preopened = false } = options;
  if (!preopened) {
    res.writeHead(200, {
      "cache-control": "no-cache",
      connection: "keep-alive",
      "content-type": "text/event-stream; charset=utf-8",
    });
  }

  writeSseEvent(res, "message_start", {
    type: "message_start",
    message: {
      ...response,
      content: [],
    },
  });

  response.content.forEach((block, index) => {
    writeSseEvent(res, "content_block_start", {
      type: "content_block_start",
      index,
      content_block: contentBlockStartShape(block),
    });

    if (block.type === "text") {
      for (const chunk of chunkString(block.text, 120)) {
        writeSseEvent(res, "content_block_delta", {
          type: "content_block_delta",
          index,
          delta: {
            type: "text_delta",
            text: chunk,
          },
        });
      }
    } else if (block.type === "tool_use" || block.type === "server_tool_use") {
      for (const chunk of chunkString(JSON.stringify(block.input), 120)) {
        writeSseEvent(res, "content_block_delta", {
          type: "content_block_delta",
          index,
          delta: {
            type: "input_json_delta",
            partial_json: chunk,
          },
        });
      }
    }

    writeSseEvent(res, "content_block_stop", {
      type: "content_block_stop",
      index,
    });
  });

  writeSseEvent(res, "message_delta", {
    type: "message_delta",
    delta: {
      stop_reason: response.stop_reason,
      stop_sequence: null,
    },
    usage: response.usage,
  });

  writeSseEvent(res, "message_stop", {
    type: "message_stop",
  });

  res.end();
}

