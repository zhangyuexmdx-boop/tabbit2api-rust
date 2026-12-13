import fs from "node:fs";

// Real-shaped inputs for src/openai-chat.js: normalize + build (stream is
// js_only in shape — it returns nothing, so its real paths are covered by the
// app cases, not by unit recordings). `undefined` travels as the codec marker.
const U = { $undefined: true };
const cases = [];
const norm = (body) => cases.push({ fn: "normalizeChatCompletionsRequest", args: [body] });
const build = (normalizedRequest, sessionResult) =>
  cases.push({ fn: "buildChatCompletionResponse", args: [normalizedRequest, sessionResult] });

const req = (extra = {}) => ({ publicModel: "tabbit/Default", requestedModel: "tabbit/priority", ...extra });
const blocks = (contentBlocks, extra = {}) => ({ contentBlocks, ...extra });
const usage = { input_tokens: 12, output_tokens: 5 };

// ---- normalize ----
norm({ model: "gpt-4o", messages: [{ role: "user", content: "hello" }] });
norm({ model: "  tabbit/priority  ", messages: [{ role: "user", content: "hi" }] });
norm({ messages: [{ role: "system", content: "be brief" }, { role: "user", content: "q" }] });
norm({ model: "m", messages: [{ role: "user", content: [{ type: "text", text: "  padded  " }] }] });
norm({ model: "m", messages: [{ role: "assistant", content: null, tool_calls: [{ id: "call_1", type: "function", function: { name: "f", arguments: "{\"a\":1}" } }] }] });
norm({ model: "m", messages: [{ role: "user", content: [{ type: "image_url", image_url: { url: "data:image/png;base64,iVBORw0KGgo=" } }] }] });
norm({ model: "m", messages: [{ role: "user", content: [{ type: "input_file", file: { filename: "a.txt", file_data: "data:text/plain;base64,aGk=" } }] }] });
norm({ model: "m", messages: [{ role: "user", content: [{ type: "file", file: { filename: "b.txt", file_data: "data:text/plain;base64,aGk=" } }] }] });
norm({ model: "m", messages: [{ role: "user", content: [{ type: "text", text: "x" }, { type: "image_url", image_url: { url: "https://example.com/a.png" } }] }], stream: true });
norm({ model: "m", messages: [{ role: "user", content: "t" }], tools: [{ type: "function", function: { name: "f", description: "d", parameters: { type: "object" } } }] });
norm({ model: "m", messages: [{ role: "user", content: "t" }], tool_choice: "auto" });
norm({ model: "m", messages: [{ role: "user", content: "t" }], tool_choice: { type: "function", function: { name: "f" } } });
norm({ model: "m", messages: [{ role: "user", content: "t" }], metadata: { user_id: "u1", n: 1e21, z: -0 } });
norm({ model: "m", messages: [{ role: "user", content: "t" }], max_tokens: 256 });
norm({ model: "m", messages: [{ role: "user", content: "t" }], max_completion_tokens: 128 });
norm({ model: "m", messages: [{ role: "user", content: "t" }], max_completion_tokens: "0", max_tokens: "64" });
norm({ model: "m", messages: [{ role: "user", content: "t" }], reasoning_effort: "high" });
norm({ model: "m", messages: [{ role: "user", content: "t" }], thinking: { type: "enabled", budget_tokens: 1024 } });
norm({ model: "m", messages: [{ role: "user", content: "t" }], reasoning: { effort: "low" } });
norm({ model: "m", messages: [{ role: "user", content: "emoji 🎉 中文 ünïcode" }] });
norm({ model: "", messages: [] });
norm({ model: "m" });
norm({});
norm(null);
norm(U);
norm("just a string");
norm([{ role: "user", content: "x" }]);
norm({ model: "m", messages: [{ role: "user", content: 42 }] });
norm({ model: "m", messages: [{ role: "user", content: [{ type: "weird", a: 1 }] }] });
norm({ model: "m", messages: [{ role: "user", content: "t" }], tools: "nope", tool_choice: 5 });
norm({ model: "m", messages: [{ role: "user", content: "line1\nline2\ttab \"q\" \\ end" }] });
norm({ model: "m", messages: [{ role: "user", content: "big 1e21 -0 0.1 12345678901234567890" }] });

// ---- build ----
build(req(), blocks([{ type: "text", text: "hello" }], { selectedModel: "tabbit/Default", usageEstimate: usage }));
build(req(), blocks([{ type: "text", text: "a" }, { type: "text", text: "b" }], { selectedModel: "", usageEstimate: usage }));
build(req(), blocks([{ type: "tool_use", id: "call_1", name: "f", input: { a: 1 } }], { usageEstimate: usage }));
build(req(), blocks([{ type: "tool_use", name: "no_id", input: {} }], { usageEstimate: usage }));
build(req(), blocks([
  { type: "text", text: "mixed" },
  { type: "tool_use", id: "call_2", name: "g", input: { s: "ünïcode 🎉" } },
  { type: "weird" },
], { selectedModel: "tabbit/x" }));
build(req(), blocks([]));
build(req(), blocks([{ type: "text", text: "  space  " }]));
build(req(), blocks([{ type: "text", text: "   " }]));
build(req(), blocks([{ type: "text", text: 5 }]));
build(req(), blocks([{ type: "text" }]));
build(req(), blocks([null]));
build(req(), { usageEstimate: usage });
build(req(), blocks([{ type: "text", text: "x" }], { usageEstimate: { input_tokens: 0, output_tokens: 0 } }));
build(req(), blocks([{ type: "text", text: "x" }], { usageEstimate: { total_tokens: 99 } }));
build(req(), blocks([{ type: "text", text: "x" }], { usageEstimate: U }));
build(req(), blocks([{ type: "tool_use", id: "call_3", name: "f", input: null }], { usageEstimate: usage }));
build(req(), blocks([{ type: "tool_use", id: "call_4", name: "f", input: { n: 1e21, z: -0, f: 0.1 } }], { usageEstimate: usage }));
build(req({ publicModel: "" }), blocks([{ type: "text", text: "x" }], { selectedModel: "tabbit/y" }));
build(req({ publicModel: null }), blocks([{ type: "text", text: "x" }], { selectedModel: "" }));
build(req(), blocks([{ type: "text", text: "line1\nline2\ttab \"q\" \\ end" }]));
build(req(), blocks([{ type: "text", text: "emoji 🎉 中文" }], { usageEstimate: { input_tokens: 1e21, output_tokens: -0 } }));
build(null, blocks([{ type: "text", text: "x" }]));
build(req(), null);
build(req(), U);

fs.writeFileSync(new URL("./openai-chat-inputs.jsonl", import.meta.url), `${cases.map((c) => JSON.stringify(c)).join("\n")}\n`);
console.log(`wrote ${cases.length} cases`);
