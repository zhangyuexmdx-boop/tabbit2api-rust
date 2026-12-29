import http from "node:http";
import {
  getBridgeHealth,
  getBridgeStats,
  getGatewayModelCatalog,
  getTabbitModels,
  getTabbitQuota,
  sendPromptToTabbit,
} from "./tabbit-web-bridge.js";
import {
  readJson,
  writeJson,
  writeOpenAiError,
  writeAnthropicError,
  safeWrite,
  safeEnd,
  writeAuthenticationError,
  isAuthorized,
  isAnthropicRequest,
  normalizedPathname,
} from "./http-utils.js";
import {
  mapGatewayModelsToOpenAi,
  mapGatewayModelsToAnthropic,
  getAnthropicModelById,
  normalizeAnthropicRequestedModel,
  resolveAnthropicModelAlias,
} from "./models.js";
import {
  contentBlocksToText,
  getSessionStats,
  normalizeAnthropicRequest,
  normalizeOpenAiRequest,
  runGatewaySession,
} from "./session-core.js";
import {
  buildAnthropicResponse,
  countAnthropicTokens,
  streamAnthropicResponse,
} from "./anthropic.js";
import { executeServerToolUse, normalizeServerToolDefinition } from "./server-tools.js";
import { validateGatewayConfig } from "./config-validation.js";
import {
  buildResponseFromBlocks,
  createTextResponseStream,
  streamTextResponse,
} from "./openai-responses.js";
import {
  buildChatCompletionResponse,
  normalizeChatCompletionsRequest,
  streamChatCompletionResponse,
} from "./openai-chat.js";
import {
  createAssistantsRuntime,
  writeAssistantSse,
} from "./openai-assistants.js";

function normalizeRequestMetadata(metadata) {
  if (metadata && typeof metadata === "object" && !Array.isArray(metadata)) {
    return metadata;
  }

  return {};
}

function statusCodeForResult(result) {
  if (result.error === "cancelled") {
    return 499;
  }

  if (result.error === "login_required" || result.failure_reason === "login_required") {
    return 401;
  }

  if (result.error === "rate_limited" || result.failure_reason === "rate_limited") {
    return 429;
  }

  if (result.error === "prompt_too_large") {
    return 413;
  }

  if (result.error === "invalid_request") {
    return 400;
  }

  if (result.error === "timeout") {
    return 504;
  }

  if (result.error === "upstream_error") {
    return 502;
  }

  if (result.failure_reason === "upstream_unavailable") {
    return 503;
  }

  return 502;
}

function errorHeadersForResult(result) {
  if (
    result.error === "rate_limited" ||
    result.failure_reason === "rate_limited"
  ) {
    const seconds = Math.max(
      1,
      Math.ceil(Number(result.retryAfterMs || 30_000) / 1000),
    );
    return { "retry-after": String(seconds) };
  }

  return {};
}

function createRequestSignal(req, res) {
  const controller = new AbortController();
  const abort = () => {
    if (!res.writableEnded) {
      controller.abort();
    }
  };
  req.once("aborted", abort);
  res.once("close", abort);
  return controller.signal;
}

function openAiErrorTypeForResult(result) {
  if (result.error === "cancelled") {
    return "cancelled";
  }

  if (result.error === "login_required" || result.failure_reason === "login_required") {
    return "authentication_error";
  }

  if (result.error === "rate_limited" || result.failure_reason === "rate_limited") {
    return "rate_limit_error";
  }

  if (result.error === "prompt_too_large" || result.error === "invalid_request") {
    return "invalid_request_error";
  }

  if (result.error === "upstream_error") {
    return "upstream_error";
  }

  return "api_error";
}

function anthropicErrorTypeForResult(result) {
  if (result.error === "login_required" || result.failure_reason === "login_required") {
    return "authentication_error";
  }

  if (result.error === "rate_limited" || result.failure_reason === "rate_limited") {
    return "rate_limit_error";
  }

  if (result.error === "prompt_too_large" || result.error === "invalid_request") {
    return "invalid_request_error";
  }

  return "api_error";
}

function logRouteResult(result, requestedModelAlias) {
  const failureDetail = result.ok
    ? ""
    : ` error=${result.error || "-"} reason=${result.failure_reason || "-"} detail=${cleanLogDetail(result.detail)}`;
  const remap = result.remappedFrom ? ` remapped=${result.remappedFrom}` : "";
  const source = result.source ? ` source=${result.source}` : "";
  console.log(
    `[tabbit-route] requested=${
      result.requestedModelAlias || requestedModelAlias || "tabbit/priority"
    }${remap} attempts=${(result.attemptedModels || []).join(" -> ") || "(none)"} final=${
      result.ok ? result.gatewayModelId || result.selectedModel : "failed"
    } fallback=${Boolean(result.fallbackHappened)}${source}${failureDetail}`,
  );
}

function cleanLogDetail(detail) {
  const text = typeof detail === "string" ? detail.replace(/\s+/g, " ").trim() : "";
  return text.length > 240 ? `${text.slice(0, 240)}…` : text || "-";
}

async function handleHealth(res, deps) {
  writeJson(res, 200, await deps.getBridgeHealth());
}

async function handleStats(res, deps) {
  const health = await deps.getBridgeHealth();
  writeJson(res, 200, {
    uptimeSec: Math.round(process.uptime()),
    bridge: getBridgeStats(),
    session: getSessionStats(),
    transport: health.transport,
    modelCache: health.modelCache,
    queue: health.queue,
  });
}

async function handleQuota(res, deps) {
  writeJson(res, 200, await deps.getTabbitQuota());
}

async function handleDebug(res, deps) {
  const health = await deps.getBridgeHealth();
  writeJson(res, 200, {
    ...health,
    stats: {
      bridge: getBridgeStats(),
      session: getSessionStats(),
    },
    flags: {
      adaptivePacing: process.env.TABBIT_ADAPTIVE_PACING || "1",
      rpmStart: process.env.TABBIT_RPM_START || "6",
      rpmMin: process.env.TABBIT_RPM_MIN || "1",
      rpmMax: process.env.TABBIT_RPM_MAX || "20",
      rpmBurst: process.env.TABBIT_RPM_BURST || "2",
      rateLimitRetries: process.env.TABBIT_RATE_LIMIT_RETRIES || "3",
      roomReuse: process.env.TABBIT_ROOM_REUSE || "1",
      promptMaxChars: process.env.TABBIT_PROMPT_MAX_CHARS || "20500",
      routeFallback: process.env.TABBIT_ROUTE_FALLBACK || "0",
      uiFallback: process.env.TABBIT_UI_FALLBACK || "0",
    },
    configWarnings: validateGatewayConfig(),
  });
}

function handleDashboard(res) {
  const html = `<!doctype html>
<html lang="zh">
<head><meta charset="utf-8"><title>Tabbit2API 状态</title>
<style>body{font:14px/1.5 system-ui;margin:24px;max-width:1100px}input{width:320px;padding:6px}button{padding:6px 12px}pre{background:#111;color:#ddd;padding:16px;overflow:auto;border-radius:8px}</style>
</head>
<body>
<h2>Tabbit2API 状态面板</h2>
<p><input id="key" placeholder="API key (TABBIT_API_KEY)"><button onclick="load()">刷新</button></p>
<pre id="out">输入 API key 后点击刷新。</pre>
<script>
async function load(){
  const key=document.getElementById('key').value || localStorage.getItem('tabbitKey') || '';
  localStorage.setItem('tabbitKey', key);
  const h={authorization:'Bearer '+key};
  try{
    const [statsResp, debugResp] = await Promise.all([fetch('/stats',{headers:h}), fetch('/debug',{headers:h})]);
    const stats = await statsResp.json();
    const debug = await debugResp.json();
    document.getElementById('out').textContent = JSON.stringify({stats, debug}, null, 2);
  }catch(error){
    document.getElementById('out').textContent = String(error);
  }
}
document.getElementById('key').value = localStorage.getItem('tabbitKey') || '';
</script>
</body></html>`;
  res.writeHead(200, { "content-type": "text/html; charset=utf-8" });
  res.end(html);
}

async function handleModels(req, res, deps) {
  const models = await deps.getGatewayModelCatalog();
  if (isAnthropicRequest(req)) {
    writeJson(res, 200, mapGatewayModelsToAnthropic(models));
    return;
  }

  writeJson(res, 200, mapGatewayModelsToOpenAi(models));
}

function getQuery(req) {
  return Object.fromEntries(
    new URL(req.url || "/", "http://127.0.0.1").searchParams.entries(),
  );
}

function splitPath(pathname) {
  return pathname.split("/").filter(Boolean);
}

function isAssistantsRoute(pathname) {
  return (
    pathname === "/v1/assistants" ||
    pathname.startsWith("/v1/assistants/") ||
    pathname === "/v1/threads" ||
    pathname.startsWith("/v1/threads/")
  );
}

function writeNotFound(res, message = "Resource was not found.") {
  writeOpenAiError(res, 404, message, "not_found_error");
}

async function handleModelById(_req, res, deps, modelId) {
  const model = getAnthropicModelById(modelId);
  if (!model) {
    writeAnthropicError(
      res,
      404,
      `Model '${modelId}' was not found.`,
      "not_found_error",
    );
    return;
  }

  await deps.getGatewayModelCatalog();
  writeJson(res, 200, model);
}

async function handleOpenAiResponses(req, res, deps) {
  const body = await readJson(req);
  const normalized = normalizeOpenAiRequest(body);
  const signal = createRequestSignal(req, res);

  if (!normalized.messages.length && !normalized.attachments.length) {
    writeOpenAiError(
      res,
      400,
      "No prompt text or attachments were found in the request body.",
      "invalid_request_error",
    );
    return;
  }

  if (body?.stream) {
    res.writeHead(200, {
      "cache-control": "no-cache",
      connection: "keep-alive",
      "content-type": "text/event-stream; charset=utf-8",
    });
    safeWrite(res, ": connected\n\n");
    const heartbeat = setInterval(() => {
      safeWrite(res, ": keep-alive\n\n");
    }, 10_000);

    let sessionResult;
    try {
      sessionResult = await deps.runGatewaySession(normalized, { signal });
    } catch (error) {
      // Headers are already out; report the failure in-band instead of leaking the throw.
      console.error(
        `[tabbit-gateway] stream session failed: ${
          error instanceof Error ? error.stack || error.message : String(error)
        }`,
      );
      sessionResult = {
        ok: false,
        error: "upstream_error",
        detail: error instanceof Error ? error.message : String(error),
      };
    } finally {
      clearInterval(heartbeat);
    }
    logRouteResult(sessionResult, body.model || "tabbit/priority");

    if (sessionResult.error === "cancelled" || signal.aborted) {
      safeEnd(res);
      return;
    }

    if (!sessionResult.ok) {
      const stream = createTextResponseStream(
        res,
        body,
        body.model || "tabbit/priority",
        { preopened: true },
      );
      stream.fail(
        sessionResult.detail || "Tabbit bridge request failed.",
        openAiErrorTypeForResult(sessionResult),
      );
      return;
    }

    const resultText = contentBlocksToText(sessionResult.contentBlocks);
    const responseBody = {
      ...body,
      metadata: {
        ...normalizeRequestMetadata(body.metadata),
        requested_model_alias: body.model || "tabbit/priority",
        attempted_models: (
          sessionResult.attemptedModels || [
            sessionResult.selectedModel || body.model,
          ]
        ).join(","),
        fallback_happened: String(Boolean(sessionResult.fallbackHappened)),
      },
    };
    await streamTextResponse(
      res,
      responseBody,
      resultText,
      sessionResult.selectedModel || body.model || "tabbit/priority",
      {
        preopened: true,
        blocks: sessionResult.contentBlocks,
        usage: sessionResult.usageEstimate,
      },
    );
    return;
  }

  const sessionResult = await deps.runGatewaySession(normalized, { signal });
  logRouteResult(sessionResult, body.model || "tabbit/priority");

  if (sessionResult.error === "cancelled" || signal.aborted) {
    return;
  }

  if (!sessionResult.ok) {
    writeOpenAiError(
      res,
      statusCodeForResult(sessionResult),
      sessionResult.detail || "Tabbit bridge request failed.",
      openAiErrorTypeForResult(sessionResult),
      errorHeadersForResult(sessionResult),
    );
    return;
  }

  const resultText = contentBlocksToText(sessionResult.contentBlocks);
  const responseBody = {
    ...body,
    metadata: {
      ...normalizeRequestMetadata(body.metadata),
      requested_model_alias: body.model || "tabbit/priority",
      attempted_models: (
        sessionResult.attemptedModels || [sessionResult.selectedModel || body.model]
      ).join(","),
      fallback_happened: String(Boolean(sessionResult.fallbackHappened)),
    },
  };

  writeJson(
    res,
    200,
    buildResponseFromBlocks(
      responseBody,
      sessionResult.contentBlocks,
      sessionResult.selectedModel || body.model || "tabbit/priority",
      sessionResult.usageEstimate,
    ),
  );
}

async function handleOpenAiChatCompletions(req, res, deps) {
  const body = await readJson(req);
  const normalized = normalizeChatCompletionsRequest(body);
  const signal = createRequestSignal(req, res);

  if (!normalized.messages.length && !normalized.attachments.length) {
    writeOpenAiError(
      res,
      400,
      "No conversation messages or attachments were provided.",
      "invalid_request_error",
    );
    return;
  }

  if (normalized.stream) {
    res.writeHead(200, {
      "cache-control": "no-cache",
      connection: "keep-alive",
      "content-type": "text/event-stream; charset=utf-8",
    });
    const created = Math.floor(Date.now() / 1000);
    safeWrite(
      res,
      `data: ${JSON.stringify({
        id: `chatcmpl_${Date.now().toString(36)}`,
        object: "chat.completion.chunk",
        created,
        model: normalized.publicModel,
        choices: [
          {
            index: 0,
            delta: { role: "assistant" },
            logprobs: null,
            finish_reason: null,
          },
        ],
      })}\n\n`,
    );
    const heartbeat = setInterval(() => {
      safeWrite(res, ": keep-alive\n\n");
    }, 10_000);

    let sessionResult;
    try {
      sessionResult = await deps.runGatewaySession(normalized, { signal });
    } catch (error) {
      // The SSE headers are already out, so an exception cannot become an HTTP error response.
      // Turn it into a failed result the stream path reports, instead of letting it escape.
      console.error(
        `[tabbit-gateway] chat stream session failed: ${
          error instanceof Error ? error.stack || error.message : String(error)
        }`,
      );
      sessionResult = {
        ok: false,
        error: "upstream_error",
        detail: error instanceof Error ? error.message : String(error),
      };
    } finally {
      clearInterval(heartbeat);
    }
    logRouteResult(sessionResult, normalized.publicModel);

    if (sessionResult.error === "cancelled" || signal.aborted) {
      safeEnd(res);
      return;
    }

    if (!sessionResult.ok) {
      safeWrite(
        res,
        `data: ${JSON.stringify({
          error: {
            message: sessionResult.detail || "Tabbit bridge request failed.",
            type: openAiErrorTypeForResult(sessionResult),
          },
        })}\n\n`,
      );
      safeWrite(res, "data: [DONE]\n\n");
      safeEnd(res);
      return;
    }

    try {
      streamChatCompletionResponse(res, normalized, sessionResult, {
        preopened: true,
        includeRole: false,
      });
    } catch (error) {
      console.error(
        `[tabbit-gateway] chat stream write failed: ${
          error instanceof Error ? error.stack || error.message : String(error)
        }`,
      );
      if (!res.writableEnded) {
        try {
          res.end();
        } catch {
          // Client already disconnected.
        }
      }
    }
    return;
  }

  const sessionResult = await deps.runGatewaySession(normalized, { signal });
  logRouteResult(sessionResult, normalized.publicModel);

  if (sessionResult.error === "cancelled" || signal.aborted) {
    return;
  }

  if (!sessionResult.ok) {
    writeOpenAiError(
      res,
      statusCodeForResult(sessionResult),
      sessionResult.detail || "Tabbit bridge request failed.",
      openAiErrorTypeForResult(sessionResult),
      errorHeadersForResult(sessionResult),
    );
    return;
  }

  writeJson(res, 200, buildChatCompletionResponse(normalized, sessionResult));
}

async function messagesForRun(runtime, threadId, runId) {
  const listed = await runtime.listMessages(threadId, { limit: 100, order: "asc" });
  if (!listed) {
    return [];
  }

  return listed.data.filter((message) => message.run_id === runId);
}

async function handleAssistants(req, res, deps, pathname) {
  const runtime = deps.assistantsRuntime;
  const parts = splitPath(pathname);
  const body =
    req.method === "POST" || req.method === "DELETE" ? await readJson(req) : {};
  const query = getQuery(req);

  if (pathname === "/v1/assistants") {
    if (req.method === "POST") {
      writeJson(res, 200, await runtime.createAssistant(body));
      return;
    }

    if (req.method === "GET") {
      writeJson(res, 200, await runtime.listAssistants(query));
      return;
    }
  }

  if (parts[1] === "assistants" && parts.length === 3) {
    const assistantId = decodeURIComponent(parts[2]);
    if (req.method === "GET") {
      const assistant = await runtime.getAssistant(assistantId);
      assistant ? writeJson(res, 200, assistant) : writeNotFound(res);
      return;
    }

    if (req.method === "POST") {
      const assistant = await runtime.updateAssistant(assistantId, body);
      assistant ? writeJson(res, 200, assistant) : writeNotFound(res);
      return;
    }

    if (req.method === "DELETE") {
      writeJson(res, 200, await runtime.deleteAssistant(assistantId));
      return;
    }
  }

  if (pathname === "/v1/threads") {
    if (req.method === "POST") {
      writeJson(res, 200, await runtime.createThread(body));
      return;
    }
  }

  if (pathname === "/v1/threads/runs" && req.method === "POST") {
    const run = await runtime.createThreadAndRun(body, deps.runGatewaySession);
    if (body.stream) {
      writeAssistantSse(
        res,
        run,
        await messagesForRun(runtime, run.thread_id, run.id),
      );
      return;
    }

    writeJson(res, 200, run);
    return;
  }

  if (parts[1] === "threads" && parts.length === 3) {
    const threadId = decodeURIComponent(parts[2]);
    if (req.method === "GET") {
      const thread = await runtime.getThread(threadId);
      thread ? writeJson(res, 200, thread) : writeNotFound(res);
      return;
    }

    if (req.method === "POST") {
      const thread = await runtime.updateThread(threadId, body);
      thread ? writeJson(res, 200, thread) : writeNotFound(res);
      return;
    }

    if (req.method === "DELETE") {
      writeJson(res, 200, await runtime.deleteThread(threadId));
      return;
    }
  }

  if (parts[1] === "threads" && parts[3] === "messages") {
    const threadId = decodeURIComponent(parts[2]);
    if (parts.length === 4 && req.method === "POST") {
      const message = await runtime.createMessage(threadId, body);
      message ? writeJson(res, 200, message) : writeNotFound(res);
      return;
    }

    if (parts.length === 4 && req.method === "GET") {
      const messages = await runtime.listMessages(threadId, query);
      messages ? writeJson(res, 200, messages) : writeNotFound(res);
      return;
    }

    if (parts.length === 5 && req.method === "GET") {
      const message = await runtime.getMessage(
        threadId,
        decodeURIComponent(parts[4]),
      );
      message ? writeJson(res, 200, message) : writeNotFound(res);
      return;
    }
  }

  if (parts[1] === "threads" && parts[3] === "runs") {
    const threadId = decodeURIComponent(parts[2]);
    if (parts.length === 4 && req.method === "POST") {
      const run = await runtime.createRun(threadId, body, deps.runGatewaySession);
      if (!run) {
        writeNotFound(res);
        return;
      }

      if (body.stream) {
        writeAssistantSse(
          res,
          run,
          await messagesForRun(runtime, threadId, run.id),
        );
        return;
      }

      writeJson(res, 200, run);
      return;
    }

    if (parts.length === 4 && req.method === "GET") {
      const runs = await runtime.listRuns(threadId, query);
      runs ? writeJson(res, 200, runs) : writeNotFound(res);
      return;
    }

    if (parts.length === 5 && req.method === "GET") {
      const run = await runtime.getRun(threadId, decodeURIComponent(parts[4]));
      run ? writeJson(res, 200, run) : writeNotFound(res);
      return;
    }

    if (
      parts.length === 6 &&
      parts[5] === "submit_tool_outputs" &&
      req.method === "POST"
    ) {
      const run = await runtime.submitToolOutputs(
        threadId,
        decodeURIComponent(parts[4]),
        body,
        deps.runGatewaySession,
      );
      if (!run) {
        writeNotFound(res);
        return;
      }

      if (body.stream) {
        writeAssistantSse(
          res,
          run,
          await messagesForRun(runtime, threadId, run.id),
        );
        return;
      }

      writeJson(res, 200, run);
      return;
    }
  }

  writeJson(res, 404, { error: "not_found" });
}

// The envelope the Rust front door reads for /v1/messages and /v1/chat/completions: the session
// it would have run, plus the normalized request the port's shaping functions take.
function rustSessionEnvelope(normalized, sessionResult, signal) {
  return {
    rejected: null,
    normalized,
    ok: Boolean(sessionResult.ok),
    error: sessionResult.error ?? null,
    failure_reason: sessionResult.failure_reason ?? null,
    retry_after_ms: sessionResult.retryAfterMs ?? null,
    detail: sessionResult.detail ?? null,
    contentBlocks: sessionResult.contentBlocks ?? [],
    selectedModel: sessionResult.selectedModel ?? null,
    attempted_models: sessionResult.attemptedModels ?? null,
    fallback_happened: Boolean(sessionResult.fallbackHappened),
    stopReason: sessionResult.stopReason ?? null,
    usageEstimate: sessionResult.usageEstimate ?? null,
    aborted: signal.aborted,
  };
}

async function handleAnthropicMessages(req, res, deps) {
  const body = await readJson(req);
  const signal = createRequestSignal(req, res);
  const normalized = normalizeAnthropicRequest(body, {
    normalizeModel: normalizeAnthropicRequestedModel,
    normalizeServerTool: normalizeServerToolDefinition,
  });

  if (normalized.invalidToolTypes.length > 0) {
    writeAnthropicError(
      res,
      400,
      `Unsupported tool type(s): ${normalized.invalidToolTypes.join(", ")}`,
      "invalid_request_error",
    );
    return;
  }

  if (!normalized.messages.length && !normalized.attachments.length) {
    writeAnthropicError(
      res,
      400,
      "No conversation messages or attachments were provided.",
      "invalid_request_error",
    );
    return;
  }

  if (body?.model && !resolveAnthropicModelAlias(body.model)) {
    writeAnthropicError(
      res,
      400,
      `Unknown Claude-compatible model '${body.model}'.`,
      "invalid_request_error",
    );
    return;
  }

  if (normalized.stream) {
    res.writeHead(200, {
      "cache-control": "no-cache",
      connection: "keep-alive",
      "content-type": "text/event-stream; charset=utf-8",
    });
    safeWrite(res, ": connected\n\n");
    const heartbeat = setInterval(() => {
      safeWrite(res, ": keep-alive\n\n");
    }, 10_000);

    let sessionResult;
    try {
      sessionResult = await deps.runGatewaySession(normalized, { signal });
    } catch (error) {
      // Headers are already out; report the failure in-band instead of leaking the throw.
      console.error(
        `[tabbit-gateway] stream session failed: ${
          error instanceof Error ? error.stack || error.message : String(error)
        }`,
      );
      sessionResult = {
        ok: false,
        error: "upstream_error",
        detail: error instanceof Error ? error.message : String(error),
      };
    } finally {
      clearInterval(heartbeat);
    }
    logRouteResult(
      sessionResult,
      normalized.publicModel || normalized.requestedModel,
    );

    if (sessionResult.error === "cancelled" || signal.aborted) {
      safeEnd(res);
      return;
    }

    if (!sessionResult.ok) {
      safeWrite(res, "event: error\n");
      safeWrite(
        res,
        `data: ${JSON.stringify({
          type: "error",
          error: {
            type: anthropicErrorTypeForResult(sessionResult),
            message: sessionResult.detail || "Tabbit bridge request failed.",
          },
        })}\n\n`,
      );
      safeEnd(res);
      return;
    }

    const response = buildAnthropicResponse(normalized, sessionResult);
    streamAnthropicResponse(res, response, { preopened: true });
    return;
  }

  const sessionResult = await deps.runGatewaySession(normalized, { signal });
  logRouteResult(sessionResult, normalized.publicModel || normalized.requestedModel);

  if (sessionResult.error === "cancelled" || signal.aborted) {
    return;
  }

  if (!sessionResult.ok) {
    writeAnthropicError(
      res,
      statusCodeForResult(sessionResult),
      sessionResult.detail || "Tabbit bridge request failed.",
      anthropicErrorTypeForResult(sessionResult),
      errorHeadersForResult(sessionResult),
    );
    return;
  }

  const response = buildAnthropicResponse(normalized, sessionResult);
  writeJson(res, 200, response);
}

async function handleAnthropicTokenCount(req, res, _deps) {
  const body = await readJson(req);
  const normalized = normalizeAnthropicRequest(body, {
    normalizeModel: normalizeAnthropicRequestedModel,
    normalizeServerTool: normalizeServerToolDefinition,
  });

  if (normalized.invalidToolTypes.length > 0) {
    writeAnthropicError(
      res,
      400,
      `Unsupported tool type(s): ${normalized.invalidToolTypes.join(", ")}`,
      "invalid_request_error",
    );
    return;
  }

  if (body?.model && !resolveAnthropicModelAlias(body.model)) {
    writeAnthropicError(
      res,
      400,
      `Unknown Claude-compatible model '${body.model}'.`,
      "invalid_request_error",
    );
    return;
  }

  writeJson(res, 200, countAnthropicTokens(normalized));
}

export function createGatewayApp(overrides = {}) {
  const deps = {
    getBridgeHealth,
    getGatewayModelCatalog,
    getRawModels: getTabbitModels,
    getTabbitQuota,
    sendPromptToTabbit,
    executeServerToolUse,
    assistantsRuntime: createAssistantsRuntime(),
    ...overrides,
  };
  if (!deps.runGatewaySession) {
    deps.runGatewaySession = (normalizedRequest) =>
      runGatewaySession(normalizedRequest, {
        sendPromptToTabbit: deps.sendPromptToTabbit,
        executeServerToolUse: deps.executeServerToolUse || executeServerToolUse,
      });
  }
  const apiKey = overrides.apiKey || process.env.TABBIT_API_KEY || "sk-tabbit-local";

  return async function app(req, res) {
    // A client that disappears mid-answer emits `error` on the response. With no listener that
    // throw is uncaught, so one dropped connection would end the whole gateway.
    res.on("error", (error) => {
      console.error(`[tabbit-gateway] response error: ${error?.message || error}`);
    });
    try {
      const pathname = normalizedPathname(req);

      // Liveness for the Rust front door: answers without touching the browser bridge.
      if (req.method === "GET" && pathname === "/__rust/alive") {
        writeJson(res, 200, { ok: true, pid: process.pid });
        return;
      }

      if (req.method === "GET" && pathname === "/health") {
        await handleHealth(res, deps);
        return;
      }

      if (req.method === "GET" && pathname === "/dashboard") {
        handleDashboard(res);
        return;
      }

      if (req.method === "GET" && pathname === "/stats") {
        if (!isAuthorized(req, apiKey)) {
          writeAuthenticationError(res, "openai");
          return;
        }

        await handleStats(res, deps);
        return;
      }

      if (req.method === "GET" && pathname === "/debug") {
        if (!isAuthorized(req, apiKey)) {
          writeAuthenticationError(res, "openai");
          return;
        }

        await handleDebug(res, deps);
        return;
      }

      if (
        req.method === "GET" &&
        pathname.startsWith("/v1/models/") &&
        isAnthropicRequest(req)
      ) {
        if (!isAuthorized(req, apiKey)) {
          writeAuthenticationError(res, "anthropic");
          return;
        }

        const modelId = decodeURIComponent(pathname.slice("/v1/models/".length));
        await handleModelById(req, res, deps, modelId);
        return;
      }

      // The Rust front door answers /v1/models with the ported catalog functions, so it
      // reads the raw list this route serves instead of the mapped one.
      if (req.method === "GET" && pathname === "/__rust/raw-models") {
        if (!isAuthorized(req, apiKey)) {
          writeAuthenticationError(res, "openai");
          return;
        }

        writeJson(res, 200, await deps.getRawModels());
        return;
      }

      // The Rust front door answers /v1/responses with the ported shaping functions, so it asks
      // for the session that route would run instead of running it itself. The `x-rust-route`
      // header picks the normalizer: "anthropic" and "chat" answer /v1/messages and
      // /v1/chat/completions the same way, defaulting to the responses normalizer.
      if (req.method === "POST" && pathname === "/__rust/session") {
        if (!isAuthorized(req, apiKey)) {
          writeAuthenticationError(res, "openai");
          return;
        }

        const routeKind = String(req.headers["x-rust-route"] || "")
          .trim()
          .toLowerCase();
        const body = await readJson(req);

        if (routeKind === "anthropic") {
          let normalized;
          try {
            normalized = normalizeAnthropicRequest(body, {
              normalizeModel: normalizeAnthropicRequestedModel,
              normalizeServerTool: normalizeServerToolDefinition,
            });
          } catch (error) {
            writeJson(res, 200, {
              rejected: {
                status: 400,
                message: error instanceof Error ? error.message : String(error),
                type: "invalid_request_error",
              },
            });
            return;
          }

          let rejected = null;
          if (normalized.invalidToolTypes.length > 0) {
            rejected = {
              status: 400,
              message: `Unsupported tool type(s): ${normalized.invalidToolTypes.join(", ")}`,
              type: "invalid_request_error",
            };
          } else if (!normalized.messages.length && !normalized.attachments.length) {
            rejected = {
              status: 400,
              message: "No conversation messages or attachments were provided.",
              type: "invalid_request_error",
            };
          } else if (body?.model && !resolveAnthropicModelAlias(body.model)) {
            rejected = {
              status: 400,
              message: `Unknown Claude-compatible model '${body.model}'.`,
              type: "invalid_request_error",
            };
          }

          if (rejected) {
            writeJson(res, 200, { rejected });
            return;
          }

          const signal = createRequestSignal(req, res);
          const sessionResult = await deps.runGatewaySession(normalized, { signal });
          writeJson(res, 200, rustSessionEnvelope(normalized, sessionResult, signal));
          return;
        }

        if (routeKind === "chat") {
          const normalized = normalizeChatCompletionsRequest(body);
          if (!normalized.messages.length && !normalized.attachments.length) {
            writeJson(res, 200, {
              rejected: {
                status: 400,
                message: "No conversation messages or attachments were provided.",
                type: "invalid_request_error",
              },
            });
            return;
          }

          const signal = createRequestSignal(req, res);
          const sessionResult = await deps.runGatewaySession(normalized, { signal });
          writeJson(res, 200, rustSessionEnvelope(normalized, sessionResult, signal));
          return;
        }

        const normalized = normalizeOpenAiRequest(body);
        if (!normalized.messages.length && !normalized.attachments.length) {
          writeJson(res, 200, { empty: true });
          return;
        }

        const signal = createRequestSignal(req, res);
        const sessionResult = await deps.runGatewaySession(normalized, { signal });
        writeJson(res, 200, {
          empty: false,
          ok: Boolean(sessionResult.ok),
          error: sessionResult.error ?? null,
          failure_reason: sessionResult.failure_reason ?? null,
          retry_after_ms: sessionResult.retryAfterMs ?? null,
          detail: sessionResult.detail ?? null,
          content_blocks: sessionResult.contentBlocks ?? [],
          attempted_models: sessionResult.attemptedModels ?? null,
          selected_model: sessionResult.selectedModel ?? null,
          fallback_happened: Boolean(sessionResult.fallbackHappened),
          stop_reason: sessionResult.stopReason ?? null,
          usage_estimate: sessionResult.usageEstimate ?? null,
          aborted: signal.aborted,
        });
        return;
      }

      if (req.method === "GET" && pathname === "/v1/models") {
        if (!isAuthorized(req, apiKey)) {
          writeAuthenticationError(res, isAnthropicRequest(req) ? "anthropic" : "openai");
          return;
        }

        await handleModels(req, res, deps);
        return;
      }

      if (req.method === "GET" && pathname === "/v1/quotas") {
        if (!isAuthorized(req, apiKey)) {
          writeAuthenticationError(res, "openai");
          return;
        }

        await handleQuota(res, deps);
        return;
      }

      if (req.method === "POST" && pathname === "/v1/messages/count_tokens") {
        if (!isAuthorized(req, apiKey)) {
          writeAuthenticationError(res, "anthropic");
          return;
        }

        await handleAnthropicTokenCount(req, res, deps);
        return;
      }

      if (req.method === "POST" && pathname === "/v1/messages") {
        if (!isAuthorized(req, apiKey)) {
          writeAuthenticationError(res, "anthropic");
          return;
        }

        await handleAnthropicMessages(req, res, deps);
        return;
      }

      if (req.method === "POST" && pathname === "/v1/responses") {
        if (!isAuthorized(req, apiKey)) {
          writeAuthenticationError(res, "openai");
          return;
        }

        await handleOpenAiResponses(req, res, deps);
        return;
      }

      if (req.method === "POST" && pathname === "/v1/chat/completions") {
        if (!isAuthorized(req, apiKey)) {
          writeAuthenticationError(res, "openai");
          return;
        }

        await handleOpenAiChatCompletions(req, res, deps);
        return;
      }

      if (isAssistantsRoute(pathname)) {
        if (!isAuthorized(req, apiKey)) {
          writeAuthenticationError(res, "openai");
          return;
        }

        await handleAssistants(req, res, deps, pathname);
        return;
      }

      writeJson(res, 404, { error: "not_found" });
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      console.error(
        `[tabbit-gateway] request failed: ${
          error instanceof Error ? error.stack || error.message : message
        }`,
      );
      if (res.headersSent) {
        if (!res.writableEnded) {
          try {
            res.end();
          } catch {
            // Client already disconnected.
          }
        }
        return;
      }

      const status =
        error instanceof SyntaxError
          ? 400
          : Number.isInteger(error?.statusCode)
            ? error.statusCode
            : 500;
      const kind =
        status === 400
          ? "invalid_request_error"
          : status === 413
            ? "invalid_request_error"
            : "api_error";
      if (isAnthropicRequest(req)) {
        writeAnthropicError(res, status, message, kind);
        return;
      }

      writeOpenAiError(res, status, message, kind);
    }
  };
}

export function createGatewayServer(overrides = {}) {
  return http.createServer(createGatewayApp(overrides));
}
