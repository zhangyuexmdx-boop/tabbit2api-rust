import fs from "node:fs";

// Builds rust/anthropic-inputs.jsonl: real-shaped inputs for src/anthropic.js, including the
// shapes that make the original throw. `undefined` travels as the record codec's marker.
const U = { $undefined: true };
const cases = [];
const norm = (body, helpers) => cases.push({ fn: "normalizeAnthropicRequest", args: [body, helpers] });
const build = (normalizedRequest, sessionResult) =>
  cases.push({ fn: "buildAnthropicResponse", args: [normalizedRequest, sessionResult] });

const png = "iVBORw0KGgoAAAANSUhEUg==";
const usage = { input_tokens: 5, output_tokens: 7, server_tool_use: { web_search_requests: 2, web_fetch_requests: 3 } };
const req = (extra = {}) => ({ publicModel: "m", requestedModel: "n", ...extra });
const blocks = (contentBlocks, extra = {}) => ({ contentBlocks, stopReason: "end_turn", usageEstimate: usage, ...extra });

// normalizeAnthropicRequest: shapes and the throws they cause.
norm({ model: "claude-sonnet-4-5", messages: [{ role: "user", content: "hello" }] }, { stream: true });
norm({ model: "claude-sonnet-4-5", messages: [{ role: "user", content: "hello" }] }, U);
norm(U, U);
norm(null, null);
norm("just a string", {});
norm(42, { stream: true });
norm([], []);
norm({ model: "m", system: "  keep me  ", messages: [{ role: "user", content: [{ type: "text", text: "  hi  " }] }] }, {});
norm({ model: "m", system: ["a", "  ", { type: "text", text: "b" }, 5, null, { noText: 1 }, true] }, {});
norm(
  {
    model: "m",
    tools: [
      {
        name: "write_file",
        description: "  writes a file  ",
        input_schema: { type: "object", properties: { path: { type: "string", description: "the path" } } },
      },
    ],
    messages: [{ role: "user", content: [{ type: "tool_use", id: "toolu_1", name: "write_file", input: { path: "a.txt" } }] }],
  },
  {},
);
norm({ model: "m", messages: [{ role: "user", content: [{ type: "tool_use", name: "x", input: {} }] }] }, {});
norm({ model: "m", messages: [{ role: "user", content: [{ type: "tool_use", id: "  toolu_9  ", name: "  y  ", input: "not an object" }] }] }, {});
norm({ model: "m", messages: [{ role: "user", content: [{ type: "tool_use", id: "toolu_3", name: "z", input: null }] }] }, {});
norm({ model: "m", tools: [{ type: "custom_tool_use", name: "x" }, { type: "   ", name: "y" }, { name: 5 }, null, "str", [{ name: "nested" }]], messages: [] }, {});
norm({ model: "m", tools: "nope", messages: [] }, {});
norm({ model: "m", tool_choice: null, messages: [] }, {});
norm({ model: "m", tool_choice: "any", messages: [] }, {});
norm({ model: "m", tool_choice: { type: "tool", name: "write_file" }, messages: [] }, {});
norm({ model: "m", metadata: { a: 1, b: { c: 2 } }, messages: [] }, {});
norm({ model: "m", metadata: "str", messages: [] }, {});
norm({ model: "m", metadata: 7, messages: [] }, {});
norm({ model: "m", metadata: null, messages: [] }, {});
norm({ model: "m", stream: 1, messages: [] }, {});
norm({ model: "m", stream: "yes", messages: [] }, {});
norm({ model: "m", stream: null, messages: [] }, {});
norm({ model: "m", max_tokens: 100, messages: [] }, {});
norm({ model: "m", max_tokens: "250", messages: [] }, {});
norm({ model: "m", max_tokens: 0, messages: [] }, {});
norm({ model: "m", max_tokens: -3, messages: [] }, {});
norm({ model: "m", max_tokens: "abc", messages: [] }, {});
norm({ model: "m", max_tokens: null, messages: [] }, {});
norm({ model: "m", max_tokens: 1.5, messages: [] }, {});
norm({ model: "m", max_tokens: true, messages: [] }, {});
norm({ model: "m", thinking: { type: "enabled", budget_tokens: 1024 }, messages: [] }, {});
norm({ model: "m", reasoning_effort: "high", messages: [] }, {});
norm({ model: "m", thinking: { type: "enabled", budget_tokens: 1024 }, reasoning_effort: "high", messages: [] }, {});
norm({ model: "m", reasoning_effort: "", messages: [] }, {});
norm({ model: "m", thinking: null, reasoning_effort: 5, messages: [] }, {});
norm({ model: "m", messages: [{ role: "user", content: { type: "text", text: "x" } }] }, {});
norm({ model: "m", messages: [{ role: "user", content: 5 }] }, {});
norm({ model: "m", messages: [{ role: "user", content: null }] }, {});
norm({ model: "m", messages: [null, 5, "str", { role: "user" }] }, {});
norm({ model: "m", messages: [{ role: "  assistant  ", content: [{ type: "text", text: "a" }] }] }, {});
norm({ model: "m", messages: [{ role: "", content: [{ type: "text", text: "a" }] }] }, {});
norm({
  model: "m",
  messages: [{ role: "user", content: [{ type: "text" }, { type: "thinking", text: "t" }, { type: "weird", a: 1 }, 5, { type: "text", text: "b" }] }],
}, {});
norm({ model: "m", messages: [{ role: "user", content: [{ type: "tool_result", tool_use_id: "t1", is_error: 1, content: "res" }] }] }, {});
norm({ model: "m", messages: [{ role: "user", content: [{ type: "tool_result", tool_use_id: "t1", content: [{ type: "text", text: "r" }, { type: "nope", x: 1 }] }] }] }, {});
norm({ model: "m", messages: [{ role: "user", content: [{ type: "tool_result", tool_use_id: "t1", content: { type: "json", value: 1 } }] }] }, {});
norm({ model: "m", messages: [{ role: "user", content: [{ type: "tool_result", tool_use_id: "t1", content: { a: 1 } }] }] }, {});
norm({ model: "m", messages: [{ role: "user", content: [{ type: "image", source: { type: "base64", media_type: "image/png", data: png }, filename: "pic" }] }] }, {});
norm({ model: "m", messages: [{ role: "user", content: [{ type: "document", source: { type: "url", url: "https://example.com/docs/a.pdf" }, name: "doc" }] }] }, {});
norm({ model: "m", messages: [{ role: "user", content: [{ type: "document", source: null }] }] }, {});
norm({ model: "m", messages: [{ role: "user", content: [{ type: "image", source: { type: "ftp", url: "ftp://x/y.png" } }] }] }, {});
norm({ model: "m", messages: [{ role: "user", content: [{ type: "image", source: { type: "base64", media_type: "image/bmp", data: png } }] }] }, {});
norm({ model: "m", messages: [{ role: "user", content: [{ type: "image", source: { type: "base64", media_type: "text/plain", data: "aGVsbG8=" } }] }] }, {});
norm({ model: "m", messages: [{ role: "user", content: [{ type: "document", source: { type: "url", url: "C:\\tmp\\a.txt" } }] }] }, {});
norm({ model: "m", messages: [{ role: "user", content: [{ type: "document", source: { type: "url", url: "   " } }] }] }, {});
norm({ model: "m", messages: [{ role: "user", content: [{ type: "document", source: { type: "url", url: "ftp://example.com/a.txt" } }] }] }, {});
norm({ model: "m", messages: [{ role: "user", content: [{ type: "image", source: { type: "base64", file_id: "file_1", media_type: "image/png", data: png } }] }] }, {});
norm({ model: "m", messages: [{ role: "user", content: [{ type: "image", source: { type: "base64", media_type: "image/png", data: "" } }] }] }, {});
norm({ model: "m", messages: [{ role: "user", content: [[[{ type: "image", source: { type: "base64", media_type: "image/png", data: png } }]]] }] }, {});
norm(
  {
    model: "m",
    messages: [
      {
        role: "user",
        content: Array.from({ length: 6 }, () => ({ type: "image", source: { type: "base64", media_type: "image/png", data: png } })),
      },
    ],
  },
  {},
);
norm({ model: "m", messages: [{ role: "user", content: [{ type: "image", source: { type: "base64", media_type: "image/gif", data: "AAA=" } }] }] }, {});
norm({ model: "m", messages: [{ role: "user", content: [{ type: "image", source: { type: "base64", media_type: "image/png", data: png }, filename: "a/b:c*d?e<f>g|h" }] }] }, {});
norm({ model: "m", messages: [{ role: "user", content: [{ type: "image", source: { type: "base64", media_type: "image/png", data: png } }] }] }, {});
norm({ model: "m", messages: [{ role: "user", content: [{ type: "document", source: { type: "url", url: "https://example.com/x" } }] }] }, {});
norm({ model: "m", messages: [{ role: "user", content: `data:image/png;base64,${png}` }] }, {});
norm({ model: "m", messages: [{ role: "user", content: "https://example.com/a.pdf" }] }, {});
norm({ model: "m", messages: [{ role: "user", content: "plain text" }] }, {});
norm({ model: "m", messages: [{ role: "user", content: [{ type: "text", text: "see report.pdf and notes.md" }] }] }, {});
norm({
  model: "m",
  messages: [
    { role: "assistant", content: [{ type: "text", text: "ok" }] },
    { role: "user", content: [{ type: "text", text: "again" }] },
  ],
}, {});
norm({ model: "m", messages: [{ role: "developer", content: [{ type: "text", text: "dev note" }] }] }, {});
norm({ model: "m", messages: [{ role: "user", content: [{ type: "tool_use", id: "toolu_1", name: "vision_analyze", input: { q: "x" } }] }] }, {});
norm({ model: "m", messages: [{ role: "user", content: [{ type: "image", source: { type: "url", url: "https://example.com/p.png" } }] }] }, {});
norm({ model: "m", messages: [{ role: "user", content: [{ type: "image", source: { type: "base64", data: png } }] }] }, {});
norm(
  { model: "m", messages: [{ role: "user", content: [{ type: "server_tool_result", result_type: "web_search_result", tool_use_id: "srv1", is_error: "yes", content: [{ type: "text", text: "r" }], extra: { cached: true } }] }] },
  { normalizeModel: "not-a-function", normalizeServerTool: "also-not" },
);

// Attachment size limits: over the 2 MiB GIF limit and over the 20 MiB per-file limit.
const b64 = (n) => Buffer.alloc(n, 0x41).toString("base64");
norm({ model: "m", messages: [{ role: "user", content: [{ type: "image", source: { type: "base64", media_type: "image/gif", data: b64(2 * 1024 * 1024 + 1) }, filename: "big.gif" }] }] }, {});
norm({ model: "m", messages: [{ role: "user", content: [{ type: "document", source: { type: "base64", media_type: "text/plain", data: b64(20 * 1024 * 1024 + 1) }, filename: "big.txt" }] }] }, {});

// buildAnthropicResponse: block mapping, model fallback, usage shape and the throws.
build({ ...req(), messages: [{ role: "user", content: [{ type: "text", text: "hi" }] }] }, {
  contentBlocks: [{ type: "text", text: "hello" }],
  stopReason: "end_turn",
  usageEstimate: { input_tokens: 12, output_tokens: 3, server_tool_use: { web_search_requests: 1, web_fetch_requests: 0 } },
});
build({ publicModel: "", requestedModel: "tabbit/x" }, blocks([{ type: "text", text: "a" }], { stopReason: "tool_use" }));
build({ publicModel: null, requestedModel: null }, blocks([], { stopReason: null, usageEstimate: { input_tokens: 0, output_tokens: 0, server_tool_use: { web_search_requests: 0, web_fetch_requests: 0 } } }));
build(req(), blocks([{ type: "tool_use", id: "toolu_1", name: "write_file", input: { path: "a.txt", note: "ünïcode 🎉" } }], { stopReason: "tool_use" }));
build(req(), blocks([{ type: "server_tool_use", id: "srvtoolu_1", name: "web_search", input: { query: "x" } }]));
build(req(), blocks([{ type: "server_tool_result", result_type: "web_search_result", tool_use_id: "srv1", is_error: true, content: [{ type: "text", text: "r" }], extra: { cached_tokens: 9 } }]));
build(req(), blocks([{ type: "server_tool_result", result_type: "web_search_result", tool_use_id: "srv1", extra: "ab" }]));
build(req(), blocks([{ type: "server_tool_result", result_type: "web_search_result", tool_use_id: "srv1", is_error: 0, extra: null }]));
build(req(), blocks([{ type: "weird", a: 1, b: null, c: "x" }]));
build(req(), blocks([{ a: 1, b: [1, 2, { c: 3 }] }]));
build(req(), blocks([null]));
build(req(), blocks([{ type: "text" }]));
build(req(), blocks([{ type: "tool_use", id: "toolu_1" }]));
build(req(), blocks([{ type: "text", text: "x" }], { usageEstimate: { input_tokens: 5, server_tool_use: { web_search_requests: 2, web_fetch_requests: 3 } } }));
build(req(), blocks([{ type: "text", text: "x" }], { usageEstimate: { input_tokens: 5, output_tokens: 7 } }));
build(req(), { stopReason: "end_turn", usageEstimate: usage });
build(req(), { contentBlocks: "not an array", stopReason: "end_turn", usageEstimate: usage });
build(req(), blocks([{ type: "text", text: "x" }], { usageEstimate: { input_tokens: 5, output_tokens: 7, server_tool_use: null } }));
build(req(), blocks([{ type: "text", text: "x" }], { usageEstimate: { input_tokens: 5, output_tokens: 7, server_tool_use: { web_search_requests: null, web_fetch_requests: "x" } } }));
build(req(), blocks([{ type: "text", text: "" }], { usageEstimate: { input_tokens: 0, output_tokens: 0, server_tool_use: { web_search_requests: 0, web_fetch_requests: 0 } } }));
build(req(), blocks([{ type: "text", text: "line one\nline two\ttab \"quoted\" \\ back" }]));
build(req(), blocks([{ type: "text", text: "big 1e21 and -0 and 0.1" }], { usageEstimate: { input_tokens: 1e21, output_tokens: -0, server_tool_use: { web_search_requests: 2, web_fetch_requests: 3 } } }));
build(req(), blocks([{ type: "tool_use", id: "toolu_1", name: "n", input: { n: 1e21, z: -0, f: 0.1, big: 12345678901234567890 } }], { stopReason: "tool_use" }));

fs.writeFileSync(new URL("./anthropic-inputs.jsonl", import.meta.url), `${cases.map((c) => JSON.stringify(c)).join("\n")}\n`);
console.log(`wrote ${cases.length} cases`);
