// >>> rust-anything: openai-responses-rs is on. `rust-anything disable ../rust/openai-responses-rs` removes this block.
// @ts-ignore
const __rustAnything_openai_responses_rs = ((p) => p && p.env.RUST_ANYTHING_MODE !== 'old' && p.env.RUST_ANYTHING_UNIT_OPENAI_RESPONSES !== 'original' && (() => { try { const m = p.getBuiltinModule('node:module'); const at = p.getBuiltinModule('node:path').join(import.meta.dirname, "../rust/openai-responses-rs/index.cjs"); return m.createRequire(at)(at) } catch (e) { if (p.env.RUST_ANYTHING_MODE === 'new') throw e } })())(globalThis.process)
// @ts-ignore
if (__rustAnything_openai_responses_rs) { extractPrompt = __rustAnything_openai_responses_rs.extractPrompt; buildTextResponse = __rustAnything_openai_responses_rs.buildTextResponse }
// <<< rust-anything: openai-responses-rs
import crypto from "node:crypto";
import { safeWrite, safeEnd } from "./http-utils.js";

function randomId(prefix) {
  return `${prefix}_${crypto.randomUUID().replaceAll("-", "")}`;
}

function createTextItem(text, itemId = randomId("msg")) {
  return {
    id: itemId,
    type: "message",
    role: "assistant",
    status: "completed",
    content: [
      {
        type: "output_text",
        text,
        annotations: [],
      },
    ],
  };
}

function createFunctionCallItem(block, itemId = randomId("fc")) {
  return {
    id: itemId,
    type: "function_call",
    status: "completed",
    call_id: block.id || randomId("call"),
    name: block.name,
    arguments: JSON.stringify(block.input || {}),
  };
}

function responseUsage(usageEstimate) {
  const input = Number(usageEstimate?.input_tokens) || 0;
  const output = Number(usageEstimate?.output_tokens) || 0;
  const total = Number(usageEstimate?.total_tokens);
  return {
    input_tokens: input,
    output_tokens: output,
    total_tokens: Number.isFinite(total) ? total : input + output,
  };
}

export function extractPrompt(body) {
  function pushTextParts(target, value) {
    if (!value) {
      return;
    }

    if (typeof value === "string") {
      const trimmed = value.trim();
      if (trimmed) {
        target.push(trimmed);
      }
      return;
    }

    if (Array.isArray(value)) {
      for (const item of value) {
        pushTextParts(target, item);
      }
      return;
    }

    if (typeof value !== "object") {
      return;
    }

    if (typeof value.text === "string") {
      pushTextParts(target, value.text);
    }

    if (typeof value.content === "string") {
      pushTextParts(target, value.content);
    }

    if (Array.isArray(value.content)) {
      pushTextParts(target, value.content);
    }
  }

  const input = body?.input;
  if (typeof input === "string") {
    return input;
  }

  if (Array.isArray(input)) {
    const chunks = [];
    for (const item of input) {
      pushTextParts(chunks, item);
    }
    return chunks.join("\n\n").trim();
  }

  return "";
}

function baseResponse(body, model, output, usage, status = "completed", error = null) {
  return {
    id: randomId("resp"),
    object: "response",
    created_at: Math.floor(Date.now() / 1000),
    status,
    error,
    incomplete_details: null,
    instructions: body?.instructions ?? null,
    max_output_tokens: body?.max_output_tokens ?? null,
    model,
    output,
    parallel_tool_calls: body?.parallel_tool_calls ?? true,
    previous_response_id: body?.previous_response_id ?? null,
    reasoning: {
      effort: body?.reasoning?.effort ?? null,
      summary: null,
    },
    store: body?.store ?? false,
    temperature: body?.temperature ?? 1,
    text: { format: { type: "text" } },
    tool_choice: body?.tool_choice ?? "auto",
    tools: body?.tools ?? [],
    top_p: body?.top_p ?? 1,
    truncation: body?.truncation ?? "disabled",
    usage,
    user: body?.user ?? null,
    metadata: body?.metadata ?? {},
  };
}

function blocksToOutput(blocks) {
  const list = Array.isArray(blocks) ? blocks : [];
  const text = list
    .filter((block) => block?.type === "text" && typeof block.text === "string")
    .map((block) => block.text)
    .join("\n\n")
    .trim();
  const toolCalls = list.filter((block) => block?.type === "tool_use");
  const output = [];
  if (text || toolCalls.length === 0) {
    output.push(createTextItem(text));
  }
  for (const block of toolCalls) {
    output.push(createFunctionCallItem(block));
  }
  return output;
}

export function buildResponseFromBlocks(body, blocks, model, usageEstimate) {
  return baseResponse(
    body,
    model,
    blocksToOutput(blocks),
    responseUsage(usageEstimate),
  );
}

export function buildTextResponse(body, text, model, usageEstimate) {
  return buildResponseFromBlocks(
    body,
    [{ type: "text", text }],
    model,
    usageEstimate,
  );
}

function writeSseEvent(res, event, data, sequenceNumber) {
  const payload = {
    type: event,
    sequence_number: sequenceNumber,
    ...data,
  };
  safeWrite(res, `event: ${event}\n`);
  safeWrite(res, `data: ${JSON.stringify(payload)}\n\n`);
}

function splitTextChunks(text) {
  const characters = Array.from(text);
  const chunks = [];
  for (let index = 0; index < characters.length; index += 80) {
    chunks.push(characters.slice(index, index + 80).join(""));
  }
  return chunks;
}

export function createTextResponseStream(res, body, model, options = {}) {
  const { preopened = false } = options;
  const response = baseResponse(body, model, [], responseUsage(options.usage));
  let started = false;
  let ended = false;
  let sequenceNumber = 0;

  function nextSequenceNumber() {
    sequenceNumber += 1;
    return sequenceNumber;
  }

  function ensureStarted() {
    if (started || ended) {
      return;
    }

    if (!preopened) {
      res.writeHead(200, {
        "cache-control": "no-cache",
        connection: "keep-alive",
        "content-type": "text/event-stream; charset=utf-8",
      });
    }

    const pendingResponse = {
      ...response,
      status: "in_progress",
      output: [],
    };

    writeSseEvent(
      res,
      "response.created",
      { response: pendingResponse },
      nextSequenceNumber(),
    );
    writeSseEvent(
      res,
      "response.in_progress",
      { response: pendingResponse },
      nextSequenceNumber(),
    );
    started = true;
  }

  function emitTextItem(item, outputIndex) {
    const text = item.content?.[0]?.text || "";
    writeSseEvent(
      res,
      "response.output_item.added",
      {
        response_id: response.id,
        output_index: outputIndex,
        item: {
          id: item.id,
          type: "message",
          role: "assistant",
          status: "in_progress",
          content: [],
        },
      },
      nextSequenceNumber(),
    );
    writeSseEvent(
      res,
      "response.content_part.added",
      {
        response_id: response.id,
        output_index: outputIndex,
        item_id: item.id,
        content_index: 0,
        part: { type: "output_text", text: "", annotations: [] },
      },
      nextSequenceNumber(),
    );
    for (const chunk of splitTextChunks(text)) {
      writeSseEvent(
        res,
        "response.output_text.delta",
        {
          response_id: response.id,
          output_index: outputIndex,
          item_id: item.id,
          content_index: 0,
          delta: chunk,
          logprobs: [],
        },
        nextSequenceNumber(),
      );
    }
    writeSseEvent(
      res,
      "response.output_text.done",
      {
        response_id: response.id,
        output_index: outputIndex,
        item_id: item.id,
        content_index: 0,
        text,
        logprobs: [],
      },
      nextSequenceNumber(),
    );
    writeSseEvent(
      res,
      "response.content_part.done",
      {
        response_id: response.id,
        output_index: outputIndex,
        item_id: item.id,
        content_index: 0,
        part: item.content[0],
      },
      nextSequenceNumber(),
    );
    writeSseEvent(
      res,
      "response.output_item.done",
      {
        response_id: response.id,
        output_index: outputIndex,
        item,
      },
      nextSequenceNumber(),
    );
  }

  function emitFunctionCallItem(item, outputIndex) {
    writeSseEvent(
      res,
      "response.output_item.added",
      {
        response_id: response.id,
        output_index: outputIndex,
        item: {
          id: item.id,
          type: "function_call",
          status: "in_progress",
          call_id: item.call_id,
          name: item.name,
          arguments: "",
        },
      },
      nextSequenceNumber(),
    );
    for (const chunk of splitTextChunks(item.arguments)) {
      writeSseEvent(
        res,
        "response.function_call_arguments.delta",
        {
          response_id: response.id,
          output_index: outputIndex,
          item_id: item.id,
          delta: chunk,
        },
        nextSequenceNumber(),
      );
    }
    writeSseEvent(
      res,
      "response.function_call_arguments.done",
      {
        response_id: response.id,
        output_index: outputIndex,
        item_id: item.id,
        arguments: item.arguments,
      },
      nextSequenceNumber(),
    );
    writeSseEvent(
      res,
      "response.output_item.done",
      {
        response_id: response.id,
        output_index: outputIndex,
        item,
      },
      nextSequenceNumber(),
    );
  }

  function complete(finalText = "", completion = {}) {
    if (ended) {
      return;
    }

    ensureStarted();
    const blocks =
      Array.isArray(completion.blocks) && completion.blocks.length
        ? completion.blocks
        : [{ type: "text", text: finalText }];
    const items = blocksToOutput(blocks);
    const usage = responseUsage(completion.usage ?? options.usage);
    const output = [];

    items.forEach((item, outputIndex) => {
      if (item.type === "function_call") {
        emitFunctionCallItem(item, outputIndex);
      } else {
        emitTextItem(item, outputIndex);
      }
      output.push(item);
    });

    const completedResponse = {
      ...response,
      status: "completed",
      output,
      usage,
    };
    writeSseEvent(
      res,
      "response.completed",
      { response: completedResponse },
      nextSequenceNumber(),
    );
    ended = true;
    safeEnd(res);
  }

  function fail(message, errorType = "api_error") {
    if (ended) {
      return;
    }

    ensureStarted();
    const failedResponse = {
      ...response,
      status: "failed",
      error: {
        message,
        type: errorType,
      },
    };
    writeSseEvent(
      res,
      "response.failed",
      { response: failedResponse },
      nextSequenceNumber(),
    );
    ended = true;
    safeEnd(res);
  }

  return {
    complete,
    fail,
    hasStarted() {
      return started;
    },
  };
}

export async function streamTextResponse(res, body, text, model, options = {}) {
  const stream = createTextResponseStream(res, body, model, options);
  stream.complete(text, {
    blocks: options.blocks,
    usage: options.usage,
  });
}

export function streamResponsesResponse(res, body, sessionResult, model, options = {}) {
  const stream = createTextResponseStream(res, body, model, {
    ...options,
    usage: sessionResult?.usageEstimate,
  });
  const blocks = Array.isArray(sessionResult?.contentBlocks)
    ? sessionResult.contentBlocks
    : [{ type: "text", text: "" }];
  stream.complete("", { blocks, usage: sessionResult?.usageEstimate });
}
