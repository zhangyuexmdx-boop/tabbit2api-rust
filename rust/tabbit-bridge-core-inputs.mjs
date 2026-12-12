// Builds rust/tabbit-bridge-core-inputs.jsonl: real inputs for the bridged unit, so the
// recorded cases exercise the happy paths instead of only error paths.
import { writeFileSync } from "node:fs"
import { fileURLToPath } from "node:url"
import { buildGatewayCatalogBundle } from "../src/tabbit-bridge-core.js"

const MARKERS = [
  "$undefined", "$utf16", "$num", "$bigint", "$date", "$regexp", "$bytes", "$buffer", "$map", "$set", "$object",
]
const single = (v, key) => v !== null && typeof v === "object" && Object.keys(v).length === 1 && key in v
const looksLikeMarker = (v) => Object.keys(v).length === 1 && MARKERS.includes(Object.keys(v)[0])

const enc = (v) => {
  if (v === undefined) return { $undefined: true }
  if (typeof v === "bigint") return { $bigint: String(v) }
  if (typeof v === "number") return Number.isFinite(v) && !Object.is(v, -0) ? v : { $num: Object.is(v, -0) ? "-0" : String(v) }
  if (typeof v === "string" && !v.isWellFormed()) return { $utf16: Array.from({ length: v.length }, (_, i) => v.charCodeAt(i)) }
  if (v === null || typeof v !== "object") return v
  if (Array.isArray(v)) return v.map(enc)
  if (v instanceof Date) return { $date: Number.isNaN(v.getTime()) ? "Invalid" : v.toISOString() }
  if (v instanceof RegExp) return { $regexp: { source: v.source, flags: v.flags } }
  if (typeof Buffer !== "undefined" && Buffer.isBuffer(v)) return { $buffer: Array.from(v) }
  if (v instanceof Uint8Array) return { $bytes: Array.from(v) }
  if (v instanceof Map) return { $map: [...v].map(([k, x]) => [enc(k), enc(x)]) }
  if (v instanceof Set) return { $set: [...v].map(enc) }
  if (typeof v.toJSON === "function") return enc(v.toJSON())
  const plain = Object.fromEntries(Object.entries(v).filter(([, x]) => typeof x !== "function").map(([k, x]) => [k, enc(x)]))
  return looksLikeMarker(plain) ? { $object: plain } : plain
}

const catalog = [
  { display_name: "Default", supports_images: true, supports_tools: true, support_thinking: false, model_access_type: "free_unlimited" },
  { display_name: "Claude-Opus-4.7", supports_images: true, supports_tools: true, support_thinking: true, model_access_type: "free_metered" },
  { display_name: "GLM-5.3-Flash", supports_images: false, supports_tools: true, support_thinking: false, model_access_type: "premium_only" },
  { display_name: "GPT-5.5", supports_images: true, supports_tools: true, support_thinking: true, model_access_type: "free_unlimited" },
  { display_name: "\u9ed8\u8ba4", supports_images: true, supports_tools: true, support_thinking: false, model_access_type: "free_unlimited" },
  { display_name: "\u00e9clair-7", model_access_type: "free_metered" },
]

const bundle = enc(buildGatewayCatalogBundle(catalog))
const emptyBundle = enc(buildGatewayCatalogBundle([]))
const noCatalogBundle = enc(buildGatewayCatalogBundle([]))
const bundleWithFree = enc(buildGatewayCatalogBundle([
  { display_name: "Default", model_access_type: "free_unlimited" },
  { display_name: "Free Tier Model", model_access_type: "free_metered" },
]))

const cases = [
  ["isGatewayModelAllowed", ["tabbit/Default"]],
  ["isGatewayModelAllowed", ["tabbit/priority"]],
  ["isGatewayModelAllowed", ["tabbit/GLM-5.3-Flash"]],
  ["isGatewayModelAllowed", ["GPT-5.5"]],
  ["isGatewayModelAllowed", [""]],
  ["filterAllowedGatewayModels", [[{ id: "tabbit/priority" }, { id: "tabbit/Default" }, { id: "tabbit/GPT-5.5" }, { id: "tabbit/MiniMax-M4" }]]],
  ["filterAllowedGatewayModels", [[{ id: "tabbit/Default" }]]],
  ["normalizeRequestedModelId", [""]],
  ["normalizeRequestedModelId", ["priority"]],
  ["normalizeRequestedModelId", ["tabbit/Default"]],
  ["normalizeRequestedModelId", ["Claude-Opus-4.7"]],
  ["normalizeRequestedModelId", ["Default"]],
  ["normalizeRequestedModelId", ["  GPT-5.5  "]],
  ["toGatewayModelId", ["Default"]],
  ["toGatewayModelId", ["Claude-Opus-4.7"]],
  ["buildGatewayCatalogBundle", [catalog]],
  ["buildGatewayCatalogBundle", [[]]],
  ["buildGatewayCatalogBundle", [[{ display_name: "Default", model_access_type: "free_unlimited" }]]],
  ["priorityRouteAttempts", [bundle]],
  ["priorityRouteAttempts", [emptyBundle]],
  ["priorityRouteAttempts", [noCatalogBundle]],
  ["priorityRouteAttempts", [bundleWithFree]],
  ["buildGatewayCatalogBundle", [[{ display_name: "Claude-Opus-4.7", model_access_type: "free_metered" }]]],
  ["buildGatewayCatalogBundle", [[{ display_name: "\u9ed8\u8ba4" }, { display_name: "\u00e9clair-7" }]]],
  ["classifyAttemptFailure", [{ ok: true }]],
  ["classifyAttemptFailure", [{ ok: false, error: "login_required" }]],
  ["classifyAttemptFailure", [{ ok: false, error: "invalid_request" }]],
  ["classifyAttemptFailure", [{ ok: false, error: "model_unavailable" }]],
  ["classifyAttemptFailure", [{ ok: false, error: "timeout" }]],
  ["classifyAttemptFailure", [{ ok: false, error: "weird", detail: "HTTP 429 rate limit" }]],
  ["classifyAttemptFailure", [{ ok: false, detail: "欢迎使用 Tabbit 浏览器" }]],
  ["classifyAttemptFailure", [{ ok: false, detail: "AI 服务暂时不可用，请稍后重试" }]],
  ["classifyAttemptFailure", [{ ok: false, detail: "" }]],
]

const text = cases
  .map(([fn, args]) => JSON.stringify({ fn, args }))
  .join("\n") + "\n"

writeFileSync(fileURLToPath(new URL("./tabbit-bridge-core-inputs.jsonl", import.meta.url)), text)
console.log(text.trim().split("\n").length + " cases written")