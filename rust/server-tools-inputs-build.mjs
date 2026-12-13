import fs from "node:fs";

// Real-shaped inputs for src/server-tools.js definition helpers.
const U = { $undefined: true };
const cases = [];
const can = (t) => cases.push({ fn: "canonicalizeServerToolType", args: [t] });
const rec = (t) => cases.push({ fn: "isRecognizedServerToolType", args: [t] });
const norm = (t) => cases.push({ fn: "normalizeServerToolDefinition", args: [t] });

["web_search", "web_search_1", "web_search_0", "web_search_123", " web_search ", "\tweb_search_2\n",
 "web_search_", "web_search__1", "web_search_1x", "web_search_1_2", "Web_Search", "WEB_SEARCH",
 "web_fetch", "web_fetch_9", "web_fetch_", "code_execution", "code_execution_12", "code_execution_1e3",
 "code_execution_-1", "code_execution_ 1", "websearch", "", " ", null, undefined, 5, true,
 [], {}, ["web_search"], { type: "web_search" }].forEach((t) => { can(t); rec(t); });

norm({ type: "web_search" });
norm({ type: " web_search_2 ", name: "  my search  ", description: "  finds things  " });
norm({ type: "web_search", name: "", description: "" });
norm({ type: "web_search", name: "   ", description: "   " });
norm({ type: "web_search", name: 5, description: 7 });
norm({ type: "code_execution_3", name: "run", description: "runs python\nin a sandbox" });
norm({ type: "web_fetch_1" });
norm({ type: "unknown", name: "x" });
norm({});
norm(null);
norm(undefined);
norm(U);
norm(5);
norm("web_search");
norm([]);
norm({ type: 5, name: "x" });
norm({ type: "web_search", name: "ünïcode 🎉", description: "line1\nline2\ttab" });

fs.writeFileSync(new URL("./server-tools-inputs.jsonl", import.meta.url), `${cases.map((c) => JSON.stringify(c)).join("\n")}\n`);
console.log(`wrote ${cases.length} cases`);
