// >>> rust-anything: openai-chat-rs is on. `rust-anything disable ../rust/openai-chat-rs` removes this block.
// @ts-ignore
const __rustAnything_openai_chat_rs = ((p) => p && p.env.RUST_ANYTHING_MODE !== 'old' && p.env.RUST_ANYTHING_UNIT_OPENAI_CHAT !== 'original' && (() => { try { const m = p.getBuiltinModule('node:module'); const at = p.getBuiltinModule('node:path').join(import.meta.dirname, "../rust/openai-chat-rs/index.cjs"); return m.createRequire(at)(at) } catch (e) { if (p.env.RUST_ANYTHING_MODE === 'new') throw e } })())(globalThis.process)
// @ts-ignore
if (__rustAnything_openai_chat_rs) { normalizeChatCompletionsRequest = __rustAnything_openai_chat_rs.normalizeChatCompletionsRequest; buildChatCompletionResponse = __rustAnything_openai_chat_rs.buildChatCompletionResponse }
// <<< rust-anything: openai-chat-rs
import crypto from "node:crypto";
import {
  collectChatAttachments,
  isOpenAiAttachmentPart,
} from "./attachments.js";
import { safeWrite, safeEnd } from "./http-utils.js";

function randomId(prefix) {
  return `${prefix}_${crypto.randomUUID().replaceAll("-", "")}`;
}

function clone(value) {
  return value == null ? value : JSON.parse(JSON.stringify(value));
}

function cleanText(value) {
  return typeof value === "string" ? value.trim() : "";
}

function textFromContentPart(part) {
  if (typeof part === "string") {
    return part;
  }

  if (Array.isArray(part)) {
    return part.map(textFromContentPart).filter(Boolean).join("\n");
  }

  if (!part || typeof part !== "object") {
    return "";
  }

  if (isOpenAiAttachmentPart(part)) {
    return "";
  }

  if (typeof part.text === "string") {
    return part.text;
  }

  if (typeof part.content === "string") {
    return part.content;
  }

  if (part.type === "input_text" && typeof part.text === "string") {
    return part.text;
  }

  if (part.type === "text" && typeof part.text === "string") {
    return part.text;
  }

  if (Array.isArray(part.content)) {
    return textFromContentPart(part.content);
  }

  return "";
}

function normalizeTextBlocks(content) {
  const text = textFromContentPart(content).trim();
  return text ? [{ type: "text", text }] : [];
}

function normalizeChatTools(tools) {
  return (Array.isArray(tools) ? tools : [])
    .map((tool) => {
      const definition =
        tool?.type === "function" && tool?.function && typeof tool.function === "object"
          ? tool.function
          : tool?.type === "function"
            ? tool
            : null;
      return definition;
    })
    .filter((definition) => cleanText(definition?.name))
    .map((definition) => ({
      kind: "client",
      name: cleanText(definition.name),
      description: cleanText(definition.description),
      inputSchema:
        definition.parameters && typeof definition.parameters === "object"
          ? clone(definition.parameters)
          : {},
    }))
    .filter((tool) => tool.name);
}

function normalizeToolChoice(toolChoice) {
  if (
    toolChoice?.type === "function" &&
    (toolChoice.function?.name || toolChoice.name)
  ) {
    return {
      type: "tool",
      name: cleanText(toolChoice.function?.name || toolChoice.name),
    };
  }

  return toolChoice ?? "auto";
}

function normalizeAssistantToolCalls(toolCalls) {
  return (Array.isArray(toolCalls) ? toolCalls : [])
    .filter((toolCall) => toolCall?.type === "function" && toolCall.function?.name)
    .map((toolCall) => {
      let input = {};
      if (typeof toolCall.function.arguments === "string") {
        try {
          input = JSON.parse(toolCall.function.arguments || "{}");
        } catch {
          input = { arguments: toolCall.function.arguments };
        }
      }

      return {
        type: "tool_use",
        id: cleanText(toolCall.id) || randomId("call"),
        name: cleanText(toolCall.function.name),
        input,
      };
    });
}

function normalizeChatMessages(messages) {
  const system = [];
  const normalizedMessages = [];

  for (const message of Array.isArray(messages) ? messages : []) {
    const role = cleanText(message?.role) || "user";
    const textBlocks = normalizeTextBlocks(message?.content);

    if (role === "system" || role === "developer") {
      system.push(...textBlocks.map((block) => block.text));
      continue;
    }

    if (role === "tool" || role === "function") {
      const toolUseId = cleanText(message?.tool_call_id) || cleanText(message?.name);
      if (textBlocks.length || toolUseId) {
        normalizedMessages.push({
          role: "user",
          content: [
            {
              type: "tool_result",
              tool_use_id: toolUseId || randomId("call"),
              is_error: false,
              content: textBlocks.length ? textBlocks : [{ type: "text", text: "" }],
            },
          ],
        });
      }
      continue;
    }

    if (role === "assistant") {
      const content = [
        ...textBlocks,
        ...normalizeAssistantToolCalls(message?.tool_calls),
      ];
      if (content.length) {
        normalizedMessages.push({ role: "assistant", content });
      }
      continue;
    }

    if (textBlocks.length) {
      normalizedMessages.push({
        role,
        content: textBlocks,
      });
    } else if (
      role === "user" &&
      Array.isArray(message?.content) &&
      message.content.some(isOpenAiAttachmentPart)
    ) {
      normalizedMessages.push({
        role,
        content: [{ type: "text", text: "Please analyze the attached file(s)." }],
      });
    }
  }

  return {
    system,
    messages: normalizedMessages,
  };
}

function ensureMessageForAttachments(messages, attachments) {
  if (messages.length || !attachments.length) {
    return messages;
  }

  return [
    {
      role: "user",
      content: [
        {
          type: "text",
          text: "Please analyze the attached file(s).",
        },
      ],
    },
  ];
}

export function normalizeChatCompletionsRequest(body) {
  const normalized = normalizeChatMessages(body?.messages);
  const attachments = collectChatAttachments(body?.messages);
  return {
    protocol: "openai-chat-completions",
    requestedModel:
      typeof body?.model === "string" && body.model.trim()
        ? body.model.trim()
        : "tabbit/priority",
    publicModel: body?.model || "tabbit/priority",
    system: normalized.system,
    messages: ensureMessageForAttachments(normalized.messages, attachments),
    attachments,
    tools: {
      client: normalizeChatTools(body?.tools),
      server: [],
    },
    toolChoice: normalizeToolChoice(body?.tool_choice),
    metadata:
      body?.metadata && typeof body.metadata === "object" ? clone(body.metadata) : {},
    stream: Boolean(body?.stream),
    maxOutputTokens:
      Number.isFinite(Number(body?.max_completion_tokens)) &&
      Number(body.max_completion_tokens) > 0
        ? Number(body.max_completion_tokens)
        : Number.isFinite(Number(body?.max_tokens)) && Number(body.max_tokens) > 0
          ? Number(body.max_tokens)
          : null,
    thinking:
      body?.thinking ??
      (body?.reasoning_effort
        ? { type: "enabled", effort: String(body.reasoning_effort) }
        : body?.reasoning?.effort
          ? { type: "enabled", effort: String(body.reasoning.effort) }
          : null),
    rawBody: clone(body),
  };
}

function responseUsage(usageEstimate = {}) {
  const inputTokens = usageEstimate.input_tokens || 1;
  const outputTokens = usageEstimate.output_tokens || 1;
  return {
    prompt_tokens: inputTokens,
    completion_tokens: outputTokens,
    total_tokens: usageEstimate.total_tokens || inputTokens + outputTokens,
  };
}

function blockToToolCall(block, index = null) {
  const call = {
    id: block.id || randomId("call"),
    type: "function",
    function: {
      name: block.name,
      arguments: JSON.stringify(block.input || {}),
    },
  };
  if (Number.isInteger(index)) {
    call.index = index;
  }
  return call;
}

function finishReasonFor(stopReason, hasToolCalls) {
  if (hasToolCalls) {
    return "tool_calls";
  }
  return stopReason === "max_tokens" || stopReason === "length" ? "length" : "stop";
}

function messageFromBlocks(blocks, stopReason = "end_turn") {
  const text = blocks
    .filter((block) => block.type === "text" && typeof block.text === "string")
    .map((block) => block.text)
    .join("\n\n")
    .trim();
  const toolCalls = blocks
    .filter((block) => block.type === "tool_use")
    .map((block) => blockToToolCall(block));

  const message = {
    role: "assistant",
    content: toolCalls.length ? null : text,
  };

  if (toolCalls.length) {
    message.tool_calls = toolCalls;
  }

  return {
    message,
    finishReason: finishReasonFor(stopReason, toolCalls.length > 0),
  };
}

export function buildChatCompletionResponse(normalizedRequest, sessionResult) {
  const { message, finishReason } = messageFromBlocks(
    sessionResult.contentBlocks,
    sessionResult.stopReason,
  );
  return {
    id: randomId("chatcmpl"),
    object: "chat.completion",
    created: Math.floor(Date.now() / 1000),
    model: sessionResult.selectedModel || normalizedRequest.publicModel,
    choices: [
      {
        index: 0,
        message,
        logprobs: null,
        finish_reason: finishReason,
      },
    ],
    usage: responseUsage(sessionResult.usageEstimate),
    system_fingerprint: null,
  };
}

function writeSseEvent(res, payload) {
  safeWrite(res, `data: ${JSON.stringify(payload)}\n\n`);
}

function splitTextChunks(text) {
  // Arrays of code points, not UTF-16 units: a regex split can cut an emoji in half.
  const characters = Array.from(text);
  const chunks = [];
  for (let index = 0; index < characters.length; index += 80) {
    chunks.push(characters.slice(index, index + 80).join(""));
  }
  return chunks;
}

function streamChatCompletionResponseJs(
  res,
  normalizedRequest,
  sessionResult,
  options = {},
) {
  const { preopened = false, includeRole = true } = options;
  const id = randomId("chatcmpl");
  const created = Math.floor(Date.now() / 1000);
  const model = sessionResult.selectedModel || normalizedRequest.publicModel;
  const text = sessionResult.contentBlocks
    .filter((block) => block.type === "text" && typeof block.text === "string")
    .map((block) => block.text)
    .join("\n\n")
    .trim();
  const toolCalls = sessionResult.contentBlocks
    .filter((block) => block.type === "tool_use")
    .map((block, index) => blockToToolCall(block, index));
  const finishReason = finishReasonFor(
    sessionResult.stopReason,
    toolCalls.length > 0,
  );
  const includeUsage = Boolean(
    normalizedRequest.rawBody?.stream_options?.include_usage,
  );

  if (!preopened) {
    res.writeHead(200, {
      "cache-control": "no-cache",
      connection: "keep-alive",
      "content-type": "text/event-stream; charset=utf-8",
    });
  }

  const baseChunk = {
    id,
    object: "chat.completion.chunk",
    created,
    model,
    system_fingerprint: null,
  };

  if (includeRole) {
    writeSseEvent(res, {
      ...baseChunk,
      choices: [{ index: 0, delta: { role: "assistant" }, logprobs: null, finish_reason: null }],
    });
  }

  if (toolCalls.length) {
    writeSseEvent(res, {
      ...baseChunk,
      choices: [
        {
          index: 0,
          delta: { tool_calls: toolCalls },
          logprobs: null,
          finish_reason: null,
        },
      ],
    });
    writeSseEvent(res, {
      ...baseChunk,
      choices: [{ index: 0, delta: {}, logprobs: null, finish_reason: finishReason }],
    });
  } else {
    for (const chunk of splitTextChunks(text)) {
      writeSseEvent(res, {
        ...baseChunk,
        choices: [
          {
            index: 0,
            delta: { content: chunk },
            logprobs: null,
            finish_reason: null,
          },
        ],
      });
    }
    writeSseEvent(res, {
      ...baseChunk,
      choices: [{ index: 0, delta: {}, logprobs: null, finish_reason: finishReason }],
    });
  }

  if (includeUsage) {
    writeSseEvent(res, {
      ...baseChunk,
      choices: [],
      usage: responseUsage(sessionResult.usageEstimate),
    });
  }

  safeWrite(res, "data: [DONE]\n\n");
  safeEnd(res);
}

// `res` stays in JavaScript: only the plain framing data crosses the napi bridge.
export function streamChatCompletionResponse(res, normalizedRequest, sessionResult, options = {}) {
  const native = __rustAnything_openai_chat_rs;
  if (
    !native ||
    typeof native.buildChatSseFrames !== "function" ||
    normalizedRequest.rawBody?.stream_options?.include_usage
  ) {
    return streamChatCompletionResponseJs(res, normalizedRequest, sessionResult, options);
  }
  const { preopened = false } = options;
  const frames = native.buildChatSseFrames(normalizedRequest, sessionResult, options);
  if (!preopened) {
    res.writeHead(200, {
      "cache-control": "no-cache",
      connection: "keep-alive",
      "content-type": "text/event-stream; charset=utf-8",
    });
  }
  for (const frame of frames) safeWrite(res, frame);
  safeEnd(res);
}
