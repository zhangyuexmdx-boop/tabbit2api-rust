import fs from "node:fs";

// Curated inputs for src/session-core.js pure helpers.
const U = { $undefined: true };
const cases = [];
const text = (blocks) => cases.push({ fn: "contentBlocksToText", args: [blocks] });
const effort = (thinking) => cases.push({ fn: "resolveThinkingEffort", args: [thinking] });
const env = (value) => cases.push({ fn: "parseStructuredEnvelope", args: [value] });

// contentBlocksToText
text([{ type: "text", text: "hello" }]);
text([{ type: "text", text: "a" }, { type: "text", text: "b" }]);
text([{ type: "text", text: "a" }, { type: "tool_use", id: "t", name: "f", input: {} }, { type: "text", text: "c" }]);
text([{ type: "text", text: "  padded  " }]);
text([{ type: "text", text: "   " }]);
text([{ type: "text", text: 5 }]);
text([{ type: "text" }]);
text([{ type: "weird", text: "x" }]);
text([]);
text([{ type: "text", text: "line1\nline2\ttab" }]);
text([{ type: "text", text: "emoji 🎉 中文" }]);
text([null]);
text([{ type: "text", text: "a" }, null]);
text([U]);
text(null);
text(U);
text("not an array");
text(42);
text({ type: "text" });

// resolveThinkingEffort
["High", "  max  ", "", "   ", U, null, 0, false, true, 42, {}, [],
 { type: "disabled" }, { type: "enabled" }, { type: "enabled", effort: " LOW " },
 { type: "enabled", reasoning_effort: "medium" }, { type: "enabled", level: "high" },
 { type: "enabled", disabled: true }, { disabled: true, effort: "high" },
 { type: "enabled", budget_tokens: 1024 }, { type: "enabled", budget_tokens: 1025 },
 { type: "enabled", budget_tokens: 4096 }, { type: "enabled", budget_tokens: 4097 },
 { type: "enabled", budget_tokens: 16384 }, { type: "enabled", budget_tokens: 16385 },
 { type: "enabled", budget_tokens: "2048" }, { type: "enabled", budget_tokens: 0 },
 { type: "enabled", budget_tokens: -5 }, { type: "enabled", budget_tokens: null, budgetTokens: 500 },
 { type: "enabled", effort: "   ", budget_tokens: 300 }, { type: "enabled", effort: 5, budget_tokens: 300 },
 { type: "thinking", budget_tokens: 300 }, { type: "enabled", budgetTokens: "1e3" }].forEach(effort);

// parseStructuredEnvelope
env('{"stop_reason":"end_turn","content":[{"type":"text","text":"hello"}]}');
env('```json\n{"stop_reason":"end_turn","content":[{"type":"text","text":"fenced"}]}\n```');
env('prefix {"stop_reason":"tool_use","content":[{"type":"text","text":"a"}]} suffix');
env('{"stop_reason":"tool_use","content":[{"type":"tool_use","name":"write_file","input":{"path":"a.txt"}}]}');
env('{"content":[{"type":"server_tool_use","name":"web_search","input":{"query":"x"}}]}');
env('{"content":[{"type":"tool_use","name":"f"},{"type":"server_tool_use","name":"web_search"}]}');
env('{"content":[]}');
env('{"content":null}');
env('{"content":[{"type":"weird"}]}');
env('{"content":[{"type":"text"}]}');
env('{"content":[{"type":"text","text":"outer","nested":1}]}');
env('{"content":[{"type":"text","text":"{\\"content\\":[{\\"type\\":\\"text\\",\\"text\\":\\"inner\\"}]}"}]}');
env('[{"content":[{"type":"text","text":"one"}]},{"content":[{"type":"text","text":"two"}]}]');
env('[{"content":[{"type":"text","text":"one"}]},{"content":[{"type":"tool_use","name":"f"}]}]');
env('[1,2,3]');
env('{"stop_reason":"tool_use","content":[{"type":"text","text":"no tools"}]}');
env('{"content":[{"type":"text","text":"dollar \$ sign"}]}');
env('not json at all');
env('"just a string"');
env(null);
env(U);
env(42);
env([{ content: [{ type: "text", text: "array root" }] }]);
env('[{"content":[]}]');
env('{"content":[{"type":"tool_use","name":"  "}]}');
env('{"content":[{"type":"tool_use","name":"f","input":"nope"}]}');
env('{"content":[{"type":"server_tool_use","name":"web_search","input":null}]}');
env('{"content":[{"type":"text","text":"  spaced  "}]}');
env('{"content":[{"type":"text","text":"mojibake Ã¤Â¸Â­"}]}');

fs.writeFileSync(new URL("./session-core-inputs.jsonl", import.meta.url), `${cases.map((c) => JSON.stringify(c)).join("\n")}\n`);
console.log(`wrote ${cases.length} cases`);
