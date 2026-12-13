import test from "node:test";
import assert from "node:assert/strict";
import os from "node:os";
import path from "node:path";

process.env.TABBIT_STATE_DIR = path.join(
  os.tmpdir(),
  `tabbit2api-test-state-${process.pid}`,
);
process.env.TABBIT_ROOM_REUSE = "1";
process.env.TABBIT_ADAPTIVE_PACING = "0";

const { createGatewayServer } = await import("../src/gateway-app.js");
const { runGatewaySession, normalizeOpenAiRequest, buildStructuredPrompt } =
  await import("../src/session-core.js");
const { normalizeChatCompletionsRequest } = await import(
  "../src/openai-chat.js"
);

function startServer(overrides = {}) {
  return new Promise((resolve) => {
    const server = createGatewayServer({
      apiKey: "test-key",
      getBridgeHealth: async () => ({
        status: "ok",
        runtimeInitialized: false,
        transport: { directApiEnabled: true, directApiUnavailable: false },
        modelCache: { cached: false, modelCount: 0 },
        queue: { active: 0, busy: false },
      }),
      getGatewayModelCatalog: async () => [],
      ...overrides,
    });
    server.listen(0, "127.0.0.1", () => {
      resolve({ server, port: server.address().port });
    });
  });
}

function stopServer(server) {
  return new Promise((resolve) => server.close(resolve));
}

function post(port, body, headers = {}) {
  return fetch(`http://127.0.0.1:${port}/v1/chat/completions`, {
    method: "POST",
    headers: {
      "content-type": "application/json",
      authorization: "Bearer test-key",
      ...headers,
    },
    body: JSON.stringify(body),
  });
}

test("rate_limited maps to HTTP 429 with Retry-After", async () => {
  const { server, port } = await startServer({
    runGatewaySession: async () => ({
      ok: false,
      error: "rate_limited",
      detail: "Tabbit API returned HTTP 429: 操作过于频繁",
      retryAfterMs: 12_000,
      requestedModelAlias: "tabbit/GLM-5.3-Flash",
      attemptedModels: [],
      fallbackHappened: false,
    }),
  });

  try {
    const response = await post(port, {
      model: "tabbit/GLM-5.3-Flash",
      messages: [{ role: "user", content: "hello" }],
    });
    assert.equal(response.status, 429);
    assert.equal(response.headers.get("retry-after"), "12");
    const body = await response.json();
    assert.equal(body.error.type, "rate_limit_error");
  } finally {
    await stopServer(server);
  }
});

test("prompt_too_large maps to HTTP 413", async () => {
  const { server, port } = await startServer({
    runGatewaySession: async () => ({
      ok: false,
      error: "prompt_too_large",
      detail: "Structured prompt is too large.",
      requestedModelAlias: "tabbit/GLM-5.3-Flash",
      attemptedModels: [],
      fallbackHappened: false,
    }),
  });

  try {
    const response = await post(port, {
      model: "tabbit/GLM-5.3-Flash",
      messages: [{ role: "user", content: "hello" }],
    });
    assert.equal(response.status, 413);
    const body = await response.json();
    assert.equal(body.error.type, "invalid_request_error");
  } finally {
    await stopServer(server);
  }
});

test("streaming sends the role chunk before the upstream run finishes", async () => {
  const { server, port } = await startServer({
    runGatewaySession: async () => {
      await new Promise((resolve) => setTimeout(resolve, 250));
      return {
        ok: true,
        contentBlocks: [{ type: "text", text: "streamed" }],
        stopReason: "end_turn",
        selectedModel: "tabbit/GLM-5.3-Flash",
        attemptedModels: ["tabbit/GLM-5.3-Flash"],
        fallbackHappened: false,
        usageEstimate: { input_tokens: 1, output_tokens: 1, total_tokens: 2 },
      };
    },
  });

  try {
    const startedAt = Date.now();
    const response = await post(port, {
      model: "tabbit/GLM-5.3-Flash",
      messages: [{ role: "user", content: "hello" }],
      stream: true,
    });
    assert.equal(response.status, 200);
    const reader = response.body.getReader();
    const { value } = await reader.read();
    const chunk = new TextDecoder().decode(value);
    assert.match(chunk, /chat\.completion\.chunk/);
    assert.match(chunk, /"role":"assistant"/);
    assert.ok(Date.now() - startedAt < 250);
    await reader.cancel();
  } finally {
    await stopServer(server);
  }
});

test("a session that throws mid-stream ends the stream and the gateway keeps serving", async () => {
  let runs = 0;
  const { server, port } = await startServer({
    runGatewaySession: async () => {
      runs += 1;
      throw new Error("session exploded after headers");
    },
  });

  try {
    const response = await post(port, {
      model: "tabbit/GLM-5.3-Flash",
      messages: [{ role: "user", content: "hello" }],
      stream: true,
    });
    assert.equal(response.status, 200);
    const text = await response.text();
    assert.match(text, /"error"/);
    assert.match(text, /\[DONE\]/);
    assert.equal(runs, 1);

    // A second request still gets an answer: the throw did not kill the server or its process.
    const health = await fetch(`http://127.0.0.1:${port}/health`);
    assert.equal(health.status, 200);
  } finally {
    await stopServer(server);
  }
});

test("runGatewaySession returns cancelled when the client aborts", async () => {
  const controller = new AbortController();
  const deps = {
    executeServerToolUse: async () => {
      throw new Error("not used");
    },
    sendPromptToTabbit: ({ signal }) =>
      new Promise((resolve) => {
        const timer = setTimeout(
          () =>
            resolve({
              ok: true,
              text: JSON.stringify({
                stop_reason: "end_turn",
                content: [{ type: "text", text: "late reply" }],
              }),
            }),
          200,
        );
        signal?.addEventListener(
          "abort",
          () => {
            clearTimeout(timer);
            resolve({
              ok: false,
              error: "cancelled",
              detail: "Request cancelled by the client.",
            });
          },
          { once: true },
        );
      }),
  };

  const normalized = normalizeOpenAiRequest({
    model: "tabbit/GLM-5.3-Flash",
    messages: [{ role: "user", content: `cancel-${Date.now()}` }],
  });

  const pending = runGatewaySession(normalized, deps, {
    signal: controller.signal,
  });
  setTimeout(() => controller.abort(), 30);
  const result = await pending;
  assert.equal(result.ok, false);
  assert.equal(result.error, "cancelled");
});

test("/stats requires auth and reports bridge/session counters", async () => {
  const { server, port } = await startServer();
  try {
    const unauthorized = await fetch(`http://127.0.0.1:${port}/stats`);
    assert.equal(unauthorized.status, 401);

    const authorized = await fetch(`http://127.0.0.1:${port}/stats`, {
      headers: { authorization: "Bearer test-key" },
    });
    assert.equal(authorized.status, 200);
    const body = await authorized.json();
    assert.ok(body.bridge);
    assert.ok(body.session);
    assert.ok(Number.isFinite(body.session.requests));
  } finally {
    await stopServer(server);
  }
});

test("compacted prompts keep the original user task", () => {
  const tools = Array.from({ length: 20 }, (_, index) => ({
    name: `tool_${index}`,
    description: "Tool description ".repeat(20),
    inputSchema: {
      type: "object",
      properties: { path: { type: "string" } },
      required: ["path"],
    },
  }));
  const messages = [
    {
      role: "user",
      content: [
        { type: "text", text: "请优化 DSH-Future 右侧栏布局并生成 HTML" },
      ],
    },
  ];
  for (let index = 0; index < 30; index += 1) {
    messages.push({
      role: "assistant",
      content: [{ type: "text", text: "步骤".repeat(600) }],
    });
    messages.push({
      role: "user",
      content: [
        {
          type: "tool_result",
          tool_use_id: `call_${index}`,
          content: [{ type: "text", text: "输出".repeat(1200) }],
        },
      ],
    });
  }
  messages.push({
    role: "user",
    content: [
      {
        type: "tool_result",
        tool_use_id: "call_last",
        content: [{ type: "text", text: "ok" }],
      },
    ],
  });

  const prompt = buildStructuredPrompt({
    requestedModel: "tabbit/GLM-5.3-Flash",
    system: [
      "You are Qoder. 工作区 C:\\Users\\Administrator\\DSH-Future ".repeat(2000),
    ],
    messages,
    tools: { client: tools, server: [] },
    toolChoice: "auto",
    attachments: [],
    thinking: null,
    maxOutputTokens: 8192,
  });

  assert.match(prompt, /Task reminder \(latest user request\):/);
  assert.ok(prompt.includes("DSH-Future 右侧栏布局"));
  assert.ok(prompt.length <= 20_500);
});

test("oversized reused-room deltas are sent in chunks", async () => {  const prompts = [];
  const deps = {
    executeServerToolUse: async () => {
      throw new Error("not used");
    },
    sendPromptToTabbit: async ({ prompt, roomId }) => {
      prompts.push({ prompt, roomId });
      return {
        ok: true,
        text: JSON.stringify({
          stop_reason: "end_turn",
          content: [{ type: "text", text: "ok" }],
        }),
        roomId: roomId || "room-chunk-1",
        gatewayModelId: "tabbit/GLM-5.3-Flash",
      };
    },
  };

  const unique = `chunk-test-${Date.now()}`;
  const first = normalizeChatCompletionsRequest({
    model: "tabbit/GLM-5.3-Flash",
    messages: [{ role: "user", content: unique }],
  });
  const firstResult = await runGatewaySession(first, deps);
  assert.equal(firstResult.ok, true);

  const bigToolResult = "long-tool-output. ".repeat(3000);
  const second = normalizeChatCompletionsRequest({
    model: "tabbit/GLM-5.3-Flash",
    messages: [
      { role: "user", content: unique },
      { role: "assistant", content: "ok" },
      { role: "tool", tool_call_id: "call_1", content: bigToolResult },
    ],
  });
  const secondResult = await runGatewaySession(second, deps);
  assert.equal(secondResult.ok, true);

  const chunkPrompts = prompts.filter((entry) =>
    entry.prompt.includes("[Tool output part"),
  );
  assert.ok(chunkPrompts.length >= 2);
  assert.ok(
    prompts.some((entry) =>
      /delivered in \d+ parts above/.test(entry.prompt),
    ),
  );
  assert.ok(chunkPrompts.every((entry) => entry.roomId === "room-chunk-1"));
});

test("/__rust/alive answers without authentication", async () => {
  const { server, port } = await startServer();

  try {
    const response = await fetch(`http://127.0.0.1:${port}/__rust/alive`);
    assert.equal(response.status, 200);
    const payload = await response.json();
    assert.equal(payload.ok, true);
  } finally {
    await stopServer(server);
  }
});

test("identical text with different attachments is never deduped", async () => {
  const seen = [];
  const deps = {
    sendPromptToTabbit: async (options) => {
      seen.push(options.attachments?.[0]?.filename || "none");
      await new Promise((resolve) => setTimeout(resolve, 80));
      return {
        ok: true,
        text: "### Answer\nattachment handled",
        gatewayModelId: "tabbit/GLM-5.3-Flash",
        attemptedModels: ["tabbit/GLM-5.3-Flash"],
        fallbackHappened: false,
      };
    },
    executeServerToolUse: async () => {
      throw new Error("no tools in this test");
    },
  };
  const base = {
    protocol: "openai-chat-completions",
    requestedModel: "tabbit/GLM-5.3-Flash",
    publicModel: "tabbit/GLM-5.3-Flash",
    system: [],
    messages: [
      { role: "user", content: [{ type: "text", text: "same visible text" }] },
    ],
    tools: { client: [], server: [] },
    stream: false,
    attachments: [],
    metadata: {},
    thinking: null,
  };
  const withImage = (filename, bytes) => ({
    ...base,
    attachments: [
      {
        filename,
        mimeType: "image/png",
        kind: "image",
        bytes,
        sizeBytes: bytes.length,
      },
    ],
  });

  const [first, second] = await Promise.all([
    runGatewaySession(withImage("a.png", "AAAA"), deps),
    runGatewaySession(withImage("b.png", "BBBB"), deps),
  ]);

  assert.equal(first.ok, true);
  assert.equal(second.ok, true);
  // Both runs execute; a shared key would have run only the first attachment.
  assert.deepEqual([...new Set(seen)].sort(), ["a.png", "b.png"]);
});
