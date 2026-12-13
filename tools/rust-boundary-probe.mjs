#!/usr/bin/env node
// Capture behaviour of the parts that must not change when the req/res boundary moves
// into Rust. Run once before the change (reference) and once after (compare).
//
//   node tools/rust-boundary-probe.mjs --out ref.json
import http from "node:http";
import fs from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

const args = process.argv.slice(2);
const argOf = (name, d) => { const i = args.indexOf(name); return i >= 0 ? args[i + 1] : d; };
const OUT = argOf("--out", "boundary.json");
const repo = path.resolve(path.dirname(new URL(import.meta.url).pathname.replace(/^\/([A-Za-z]:)/, "$1")), "..");
const load = (rel) => import(pathToFileURL(path.join(repo, rel)).href);

const out = { httpUtils: [], chatSse: null };

const hu = await load("src/http-utils.js");
const staticReqs = [
  { url: "/v1/messages", headers: { authorization: "Bearer sk-1", "x-api-key": null, "anthropic-version": "2023-06-01" } },
  { url: "/v1/v1/models/x", headers: { authorization: "bearer  sk-2 " } },
  { url: "v1/models/y", headers: { "x-api-key": "  k  " } },
  { url: "/x", headers: {} },
  { url: null, headers: null },
  null,
  { url: 0, headers: 5 },
];
const record = (req) => ({
  bearer: safe(() => hu.extractBearerToken(req)),
  anthropicKey: safe(() => hu.extractAnthropicApiKey(req)),
  isAnthropic: safe(() => hu.isAnthropicRequest(req)),
  pathname: safe(() => hu.normalizedPathname(req)),
  authorized: safe(() => hu.isAuthorized(req, "sk-1")),
});
function safe(fn) {
  try { return { ok: fn() }; } catch (e) { return { err: e.constructor.name + ": " + (e.message || "") }; }
}
for (const req of staticReqs) out.httpUtils.push(record(req));

// Real IncomingMessage: the live gateway path that used to crash the encoder.
const server = http.createServer((req, res) => {
  try {
    out.httpUtils.push(record(req));
    res.end("ok");
  } catch (e) {
    out.httpUtils.push({ crash: String(e?.stack || e) });
    res.end("err");
  }
});
await new Promise((r) => server.listen(0, "127.0.0.1", r));
const port = server.address().port;
await new Promise((resolve) => {
  const request = http.request({ host: "127.0.0.1", port, path: "/v1/models/live", method: "GET", headers: { authorization: "Bearer sk-1", "anthropic-version": "x" } }, (res) => { res.resume(); res.on("end", resolve); });
  request.end();
});
server.close();

// Chat SSE frames through a mock res.
const chat = await load("src/openai-chat.js");
const calls = [];
const mockRes = {
  headersSent: false, writableEnded: false, destroyed: false,
  writeHead(code, headers) { calls.push(["writeHead", code, headers]); this.headersSent = true; },
  write(chunk) { calls.push(["write", chunk]); },
  end() { calls.push(["end"]); this.writableEnded = true; },
};
const normalized = { publicModel: "tabbit/Default", requestedModel: "tabbit/priority" };
const session = {
  selectedModel: "tabbit/Default",
  usageEstimate: { input_tokens: 3, output_tokens: 2, server_tool_use: { web_search_requests: 0, web_fetch_requests: 0 } },
  contentBlocks: [{ type: "text", text: "hello world" }],
};
const toolSession = {
  ...session,
  contentBlocks: [{ type: "tool_use", id: "call_1", name: "write_file", input: { path: "a.txt" } }],
};
chat.streamChatCompletionResponse(mockRes, normalized, session, {});
const callsText = mockRes.writableEnded ? "ok" : "not-ended";
const toolCalls = [];
const toolRes = { ...mockRes, headersSent: false, writableEnded: false, writeHead(c, h) { calls.push(["writeHead", c, h]); }, write(ch) { toolCalls.push(["write", ch]); }, end() { toolCalls.push(["end"]); } };
chat.streamChatCompletionResponse(toolRes, normalized, toolSession, { preopened: true, includeRole: false });

const normalize = (value) => JSON.parse(JSON.stringify(value)
  .replace(/[0-9a-f]{32}/g, "<uuid>")
  .replace(/(\\?"created\\?":)\d+/g, (_match, prefix) => prefix + "0"));
out.chatSse = { calls: normalize(calls), ended: callsText, toolCalls: normalize(toolCalls) };

fs.writeFileSync(OUT, JSON.stringify(out, null, 1));
console.log(`wrote ${OUT} (httpCases=${out.httpUtils.length}, frames=${calls.length})`);
