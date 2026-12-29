import assert from "node:assert/strict";
import os from "node:os";
import path from "node:path";
import test from "node:test";

process.env.TABBIT_STATE_DIR = path.join(
  os.tmpdir(),
  `tabbit2api-agent-compat-${process.pid}`,
);
process.env.TABBIT_ADAPTIVE_PACING = "0";
process.env.TABBIT_ROOM_REUSE = "0";

const { createGatewayServer } = await import("../src/gateway-app.js");
const { normalizeOpenAiRequest, buildStructuredPrompt, parseStructuredEnvelope } =
  await import("../src/session-core.js");
const { normalizeChatCompletionsRequest } = await import("../src/openai-chat.js");
const {
  resolveAnthropicModelAlias,
  normalizeAnthropicRequestedModel,
  getAnthropicModelById,
  mapGatewayModelsToAnthropic,
} = await import("../src/models.js");
const { buildAnthropicResponse } = await import("../src/anthropic.js");
const { buildChatCompletionResponse } = await import("../src/openai-chat.js");

const flatWeatherTool = {
  type: "function",
  name: "get_weather",
  description: "Get weather for a city",
  parameters: {
    type: "object",
    properties: { city: { type: "string" } },
    required: ["city"],
  },
};

const toolSessionResult = {
  ok: true,
  contentBlocks: [
    { type: "tool_use", id: "call_1", name: "get_weather", input: { city: "北京" } },
  ],
  stopReason: "tool_use",
  selectedModel: "tabbit/Default",
  attemptedModels: ["tabbit/Default"],
  fallbackHappened: false,
  usageEstimate: { input_tokens: 12, output_tokens: 7, total_tokens: 19 },
};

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
      getGatewayModelCatalog: async () => [
        { id: "tabbit/Default", displayName: "Default", tabbit_display_name: "Default" },
      ],
      runGatewaySession: async () => toolSessionResult,
      ...overrides,
    });
    server.listen(0, "127.0.0.1", () => {
      resolve({ server, baseUrl: `http://127.0.0.1:${server.address().port}` });
    });
  });
}

function stopServer(server) {
  return new Promise((resolve) => server.close(resolve));
}

test("Responses normalizes flat function tools and function_call/output items", () => {
  const normalized = normalizeOpenAiRequest({
    model: "tabbit/Default",
    input: [
      { role: "user", content: "查询北京天气" },
      {
        type: "function_call",
        call_id: "call_1",
        name: "get_weather",
        arguments: '{"city":"北京"}',
      },
      { type: "function_call_output", call_id: "call_1", output: '{"temp":21}' },
      { role: "user", content: "根据工具结果回答" },
    ],
    tools: [flatWeatherTool],
    tool_choice: { type: "function", name: "get_weather" },
  });

  assert.equal(normalized.tools.client.length, 1);
  assert.equal(normalized.tools.client[0].name, "get_weather");
  assert.equal(normalized.toolChoice.type, "tool");
  assert.equal(normalized.toolChoice.name, "get_weather");
  assert.deepEqual(normalized.messages[1], {
    role: "assistant",
    content: [
      {
        type: "tool_use",
        id: "call_1",
        name: "get_weather",
        input: { city: "北京" },
      },
    ],
  });
  assert.equal(normalized.messages[2].role, "user");
  assert.equal(normalized.messages[2].content[0].type, "tool_result");
  assert.equal(normalized.messages[2].content[0].tool_use_id, "call_1");
  assert.equal(normalized.messages[2].content[0].content[0].text, '{"temp":21}');
  assert.match(buildStructuredPrompt(normalized), /get_weather/);
});

test("Responses non-stream returns function_call output and real usage", async () => {
  const { server, baseUrl } = await startServer();
  try {
    const response = await fetch(`${baseUrl}/v1/responses`, {
      method: "POST",
      headers: {
        Authorization: "Bearer test-key",
        "content-type": "application/json",
      },
      body: JSON.stringify({
        model: "tabbit/Default",
        input: "查询北京天气",
        tools: [flatWeatherTool],
      }),
    });
    const body = await response.json();
    assert.equal(response.status, 200);
    assert.equal(body.status, "completed");
    assert.equal(body.output.length, 1);
    assert.equal(body.output[0].type, "function_call");
    assert.equal(body.output[0].call_id, "call_1");
    assert.equal(body.output[0].name, "get_weather");
    assert.deepEqual(JSON.parse(body.output[0].arguments), { city: "北京" });
    assert.deepEqual(body.usage, {
      input_tokens: 12,
      output_tokens: 7,
      total_tokens: 19,
    });
  } finally {
    await stopServer(server);
  }
});

test("Responses stream emits function_call events and usage", async () => {
  const { server, baseUrl } = await startServer();
  try {
    const response = await fetch(`${baseUrl}/v1/responses`, {
      method: "POST",
      headers: {
        Authorization: "Bearer test-key",
        "content-type": "application/json",
      },
      body: JSON.stringify({
        model: "tabbit/Default",
        input: "查询北京天气",
        tools: [flatWeatherTool],
        stream: true,
      }),
    });
    const text = await response.text();
    const events = text
      .split("\n\n")
      .filter(Boolean)
      .map((chunk) => chunk.split("\n").find((line) => line.startsWith("data: ")))
      .filter(Boolean)
      .map((line) => JSON.parse(line.slice(6)));

    const types = events.map((event) => event.type);
    assert.equal(types[0], "response.created");
    assert.ok(types.includes("response.output_item.added"));
    assert.ok(types.includes("response.function_call_arguments.delta"));
    assert.ok(types.includes("response.function_call_arguments.done"));
    assert.ok(types.includes("response.output_item.done"));
    const completed = events.at(-1);
    assert.equal(completed.type, "response.completed");
    assert.equal(completed.response.output[0].type, "function_call");
    assert.equal(completed.response.usage.total_tokens, 19);
  } finally {
    await stopServer(server);
  }
});

test("Chat Completions final tool_calls omit index while stream deltas carry it", async () => {
  const nonStream = buildChatCompletionResponse(
    normalizeChatCompletionsRequest({
      model: "tabbit/Default",
      messages: [{ role: "user", content: "hi" }],
    }),
    toolSessionResult,
  );
  assert.equal(nonStream.choices[0].finish_reason, "tool_calls");
  assert.equal("index" in nonStream.choices[0].message.tool_calls[0], false);

  const { server, baseUrl } = await startServer();
  try {
    const response = await fetch(`${baseUrl}/v1/chat/completions`, {
      method: "POST",
      headers: {
        Authorization: "Bearer test-key",
        "content-type": "application/json",
      },
      body: JSON.stringify({
        model: "tabbit/Default",
        messages: [{ role: "user", content: "hi" }],
        tools: [
          {
            type: "function",
            function: { name: "get_weather", parameters: { type: "object" } },
          },
        ],
        stream: true,
        stream_options: { include_usage: true },
      }),
    });
    const text = await response.text();
    const payloads = text
      .split("\n\n")
      .filter((chunk) => chunk.startsWith("data: {"))
      .map((chunk) => JSON.parse(chunk.slice(6)));
    const toolChunk = payloads.find((payload) => payload.choices?.[0]?.delta?.tool_calls);
    assert.equal(toolChunk.choices[0].delta.tool_calls[0].index, 0);
    const usageChunk = payloads.find((payload) => payload.usage);
    assert.equal(usageChunk.choices.length, 0);
    assert.equal(usageChunk.usage.total_tokens, 19);
  } finally {
    await stopServer(server);
  }
});

test("tool_choice none hides tools and does not let a tool call through", () => {
  const normalized = normalizeChatCompletionsRequest({
    model: "tabbit/Default",
    messages: [{ role: "user", content: "hi" }],
    tools: [
      {
        type: "function",
        function: { name: "get_weather", parameters: { type: "object" } },
      },
    ],
    tool_choice: "none",
  });
  const prompt = buildStructuredPrompt(normalized);
  assert.doesNotMatch(prompt, /get_weather/);
});

test("Anthropic aliases accept Claude names and tabbit models, reject unknown ones", () => {
  assert.equal(
    normalizeAnthropicRequestedModel("claude-sonnet-4-20250514"),
    "tabbit/priority",
  );
  assert.equal(
    normalizeAnthropicRequestedModel("tabbit/Default"),
    "tabbit/Default",
  );
  assert.equal(normalizeAnthropicRequestedModel("not-a-model"), "not-a-model");
  assert.equal(resolveAnthropicModelAlias("not-a-model"), null);
  assert.equal(getAnthropicModelById("tabbit/Default").id, "tabbit/Default");
  assert.equal(getAnthropicModelById("claude-opus-4-5").id, "claude-opus-4-5");

  const listed = mapGatewayModelsToAnthropic([
    { id: "tabbit/Default", tabbit_display_name: "Default" },
  ]);
  assert.deepEqual(
    listed.data.map((entry) => entry.id),
    ["tabbit/priority", "tabbit/Default"],
  );

  const anthropic = buildAnthropicResponse(
    { publicModel: "claude-sonnet-4-20250514", requestedModel: "tabbit/priority" },
    toolSessionResult,
  );
  assert.equal(anthropic.content[0].type, "tool_use");
  assert.equal(anthropic.stop_reason, "tool_use");
  assert.equal(anthropic.usage.input_tokens, 12);
});

test("attachment-only turns keep a placeholder in multi-turn history", () => {
  const chat = normalizeChatCompletionsRequest({
    model: "tabbit/Default",
    messages: [
      { role: "user", content: "先看一下" },
      {
        role: "user",
        content: [
          {
            type: "image_url",
            image_url: {
              url: "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==",
            },
          },
        ],
      },
    ],
  });
  assert.equal(chat.messages.at(-1).content[0].type, "text");
  assert.match(chat.messages.at(-1).content[0].text, /attached file/);
});

test("structured envelope parses string tool input", () => {
  const parsed = parseStructuredEnvelope(
    JSON.stringify({
      stop_reason: "tool_use",
      content: [
        {
          type: "tool_use",
          id: "call_1",
          name: "get_weather",
          input: '{"city":"上海"}',
        },
      ],
    }),
  );
  assert.deepEqual(parsed.contentBlocks[0].input, { city: "上海" });
});

test("unknown tool names are retried with an error result instead of failing the turn", async () => {
  const { runGatewaySession } = await import("../src/session-core.js");
  let calls = 0;
  const result = await runGatewaySession(
    normalizeChatCompletionsRequest({
      model: "tabbit/Default",
      messages: [{ role: "user", content: "查询北京天气" }],
      tools: [
        {
          type: "function",
          function: { name: "get_weather", parameters: { type: "object" } },
        },
      ],
    }),
    {
      sendPromptToTabbit: async () => {
        calls += 1;
        if (calls === 1) {
          return {
            ok: true,
            text: JSON.stringify({
              stop_reason: "tool_use",
              content: [
                { type: "tool_use", id: "bad_1", name: "made_up_tool", input: {} },
              ],
            }),
            gatewayModelId: "tabbit/Default",
            attemptedModels: ["tabbit/Default"],
          };
        }
        return {
          ok: true,
          text: JSON.stringify({
            stop_reason: "end_turn",
            content: [{ type: "text", text: "无法调用该工具。" }],
          }),
          gatewayModelId: "tabbit/Default",
          attemptedModels: ["tabbit/Default"],
        };
      },
      executeServerToolUse: async () => ({}),
    },
    {},
  );
  assert.equal(calls, 2);
  assert.equal(result.ok, true);
  assert.equal(result.contentBlocks.at(-1).text, "无法调用该工具。");
});
