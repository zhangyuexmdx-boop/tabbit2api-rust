import { Buffer } from "node:buffer";
import crypto from "node:crypto";

import {
  LAB_PROFILE_DIR,
  TABBIT_CHAT_URL,
  TABBIT_MODELS_URL,
  TABBIT_USER_DATA_DIR,
  TABBIT_WEB_ORIGIN,
} from "./config.js";
import { materializeAttachmentsForUpload } from "./attachments.js";
import { prepareLabProfile } from "./profile.js";
import { syncTabbitCookiesFromLocalAgent } from "./tabbit-cookie-sync.js";
import { launchTabbitSession, openPage } from "./tabbit-session.js";
import {
  buildGatewayCatalogBundle,
  classifyAttemptFailure,
  filterAllowedGatewayModels,
  normalizeRequestedModelId,
  priorityRouteAttempts,
  resolveRoutePlan,
  toGatewayModelId,
} from "./tabbit-bridge-core.js";

export { classifyAttemptFailure, toGatewayModelId } from "./tabbit-bridge-core.js";

const DEFAULT_TIMEOUT_MS = Number(process.env.TABBIT_SEND_TIMEOUT_MS || 180_000);
const MODEL_CACHE_MS = Number(process.env.TABBIT_MODEL_CACHE_MS || 300_000);
const QUOTA_CACHE_MS = Number(process.env.TABBIT_QUOTA_CACHE_MS || 30_000);
const ROUTE_FALLBACK =
  String(process.env.TABBIT_ROUTE_FALLBACK ?? "0").toLowerCase() !== "0";
const DIRECT_API_ENABLED =
  String(process.env.TABBIT_DIRECT_API ?? "1").toLowerCase() !== "0";
const RPM_START = Number(process.env.TABBIT_RPM_START || 6);
const RPM_MIN = Number(process.env.TABBIT_RPM_MIN || 1);
const RPM_MAX = Number(process.env.TABBIT_RPM_MAX || 20);
const RPM_BURST = Math.max(1, Number(process.env.TABBIT_RPM_BURST || 2));
const RATE_LIMIT_MAX_RETRIES = Number(
  process.env.TABBIT_RATE_LIMIT_RETRIES || 3,
);
const ADAPTIVE_PACING =
  String(process.env.TABBIT_ADAPTIVE_PACING ?? "1").toLowerCase() !== "0";
const UI_FALLBACK_ENABLED =
  String(process.env.TABBIT_UI_FALLBACK ?? "0").toLowerCase() !== "0";

let currentRpm = Math.max(RPM_MIN, Math.min(RPM_MAX, RPM_START));
let bucketTokens = RPM_BURST;
let bucketUpdatedAt = Date.now();
let consecutiveSuccesses = 0;

const bridgeStats = {
  runs: 0,
  ok: 0,
  failed: 0,
  rateLimited: 0,
  retried: 0,
  cancelled: 0,
  authFailures: 0,
};

export function getBridgeStats() {
  return {
    ...bridgeStats,
    activeSends: activeSendCount,
    currentRpm,
    tokensAvailable: Number(bucketTokens.toFixed(2)),
    retryAfterMs: retryAfterMsForRateLimit(),
  };
}

function retryAfterMsForRateLimit() {
  return Math.max(1000, Math.ceil(60_000 / Math.max(1, currentRpm)));
}

function refillBucket() {
  const now = Date.now();
  const perMs = currentRpm / 60_000;
  bucketTokens = Math.min(
    RPM_BURST,
    bucketTokens + (now - bucketUpdatedAt) * perMs,
  );
  bucketUpdatedAt = now;
}

function isRateLimitFailure(result) {
  if (!result || result.ok) {
    return false;
  }

  if (result.error === "rate_limited") {
    return true;
  }

  const detail = cleanText(result.detail);
  if (/操作过于频繁|rate[\s-]?limit|too many requests|frequent/i.test(detail)) {
    return true;
  }

  return /HTTP\s*429/i.test(detail) && !/欢迎使用|492/i.test(detail);
}

function sleepAbortable(ms, signal) {
  return new Promise((resolve, reject) => {
    if (signal?.aborted) {
      reject(new Error("cancelled"));
      return;
    }

    const timer = setTimeout(resolve, ms);
    const onAbort = () => {
      clearTimeout(timer);
      reject(new Error("cancelled"));
    };
    signal?.addEventListener("abort", onAbort, { once: true });
  });
}

async function paceDirectRun(signal) {
  if (!ADAPTIVE_PACING) {
    return true;
  }

  while (true) {
    refillBucket();
    if (bucketTokens >= 1) {
      bucketTokens -= 1;
      return true;
    }

    const waitMs = Math.ceil(
      (1 - bucketTokens) / (currentRpm / 60_000),
    );
    const jittered = Math.max(
      250,
      Math.round(waitMs * (0.8 + Math.random() * 0.4)),
    );
    if (jittered > 500) {
      console.log(`[tabbit-pace] waiting ${jittered}ms (rpm=${currentRpm})`);
    }
    try {
      await sleepAbortable(jittered, signal);
    } catch {
      return false;
    }
  }
}

function noteDirectSuccess() {
  if (!ADAPTIVE_PACING) {
    return;
  }

  consecutiveSuccesses += 1;
  if (consecutiveSuccesses >= 6 && currentRpm < RPM_MAX) {
    currentRpm = Math.min(RPM_MAX, currentRpm + 1);
    consecutiveSuccesses = 0;
    console.log(`[tabbit-pace] rpm increased to ${currentRpm}`);
  }
}

function noteRateLimit(detail) {
  if (!ADAPTIVE_PACING) {
    return;
  }

  consecutiveSuccesses = 0;
  currentRpm = Math.max(RPM_MIN, Math.floor(currentRpm / 2));
  bucketTokens = 0;
  bucketUpdatedAt = Date.now();
  console.log(
    `[tabbit-pace] rate limited, rpm decreased to ${currentRpm} (${cleanText(detail).slice(0, 80)})`,
  );
}

function cancelledResult(roomId) {
  return {
    ok: false,
    error: "cancelled",
    detail: "Request cancelled by the client.",
    source: "direct_api",
    ...(roomId ? { roomId } : {}),
  };
}

const DIRECT_AGENT_PLAN =
  String(process.env.TABBIT_AGENT_PLAN ?? "0").toLowerCase() === "1";
const DEVICE_ID_HASH =
  process.env.TABBIT_DEVICE_ID_HASH ||
  "ee9fd9baacc0f379c779d21c5a6831905045ec987a9e51a7a819e55031658aff";
const LARGE_AGENT_PROMPT_CHARS = 20_500;

let bridgePromise = null;
let chatPagePromise = null;
let modelCache = null;
let quotaCache = null;
let sendQueue = Promise.resolve();
let activeSendCount = 0;
let lastBridgeError = null;
let streamSequence = 0;
let pageModuleSendUnavailable = false;
let directApiDisabledUntil = 0;
const DIRECT_RETRY_COOLDOWN_MS = Number(
  process.env.TABBIT_DIRECT_RETRY_MS || 60_000,
);
// Tabbit sometimes ends a direct run with no visible text, especially when a long thinking
// session outlives the upstream stream. A fresh run id (and, on later attempts, a fresh room)
// usually returns the answer; without this a 5-minute run was surfaced as a hard failure.
const EMPTY_RESPONSE_RETRIES = Math.max(
  0,
  Math.min(5, Number(process.env.TABBIT_EMPTY_RETRIES ?? 2)),
);
// HTTP 409 "client_run_id ... already belongs to room ..." means the id itself is burned.
// Regenerate it and retry at once instead of cooling the whole direct API down for 60s.
const RUN_ID_CONFLICT_RETRIES = Math.max(
  0,
  Math.min(5, Number(process.env.TABBIT_RUN_ID_RETRIES ?? 2)),
);

function serializeError(error) {
  return error instanceof Error ? error.message : String(error);
}

function rememberBridgeError(error, source) {
  lastBridgeError = {
    source,
    message: serializeError(error),
    at: new Date().toISOString(),
  };
}

function summarizePath(value) {
  const parts = cleanText(value).split(/[\\/]+/).filter(Boolean);
  if (parts.length <= 2) {
    return parts.join("/");
  }

  return `.../${parts.slice(-2).join("/")}`;
}

function bridgeDiagnostics(profile = null) {
  const syncWarnings = Array.isArray(profile?.syncWarnings)
    ? profile.syncWarnings
    : [];
  return {
    modelCache: {
      cached: Boolean(modelCache),
      modelCount: modelCache?.models?.length || 0,
      expiresAt: modelCache?.expiresAt || null,
      ttlMs: modelCache ? Math.max(0, modelCache.expiresAt - Date.now()) : 0,
    },
    queue: {
      active: activeSendCount,
      busy: activeSendCount > 0,
    },
    runtimeProfile: {
      labProfileDir: summarizePath(profile?.labProfileDir || LAB_PROFILE_DIR),
      defaultProfileDir: summarizePath(profile?.defaultProfileDir || ""),
      syncWarnings,
    },
    transport: {
      directApiEnabled: DIRECT_API_ENABLED,
      directApiUnavailable: Date.now() < directApiDisabledUntil,
      pageModuleSendUnavailable,
    },
    pacing: {
      adaptive: ADAPTIVE_PACING,
      rpm: currentRpm,
      tokens: Number(bucketTokens.toFixed(2)),
    },
    lastBridgeError,
  };
}

function runExclusively(task) {
  const nextTask = sendQueue.catch(() => {}).then(async () => {
    activeSendCount += 1;
    try {
      return await task();
    } finally {
      activeSendCount -= 1;
    }
  });
  sendQueue = nextTask.catch(() => {});
  return nextTask;
}

function cleanText(value) {
  return typeof value === "string" ? value.trim() : "";
}

function isNavigationContextError(error) {
  return /execution context was destroyed|cannot find context with specified id/i.test(
    serializeError(error),
  );
}

async function waitForTabbitPageReady(page) {
  try {
    await page.waitForLoadState("domcontentloaded", { timeout: 30_000 });
  } catch {
    // A client-side route may already be transitioning to the session page.
  }
  await page.waitForFunction(
    () => Array.isArray(globalThis.webpackChunk_N_E),
    null,
    { timeout: 30_000 },
  );
  await page.waitForTimeout(300);
}

export async function evaluateTabbitPageWithNavigationRetry(
  page,
  evaluator,
  argument,
  { preparePage = waitForTabbitPageReady } = {},
) {
  try {
    return await page.evaluate(evaluator, argument);
  } catch (error) {
    if (!isNavigationContextError(error)) {
      throw error;
    }
    await preparePage(page);
    return page.evaluate(evaluator, argument);
  }
}

export function shouldFallbackToTabbitUi(result) {
  return Boolean(
    result &&
      !result.ok &&
      result.error === "send_threw" &&
      /Unable to find Tabbit (?:sendMessage function|chat mode constants)/i.test(
        cleanText(result.detail),
      ),
  );
}

function isUiPageFailure(result) {
  if (!result || result.ok) {
    return false;
  }

  const detail = cleanText(result.detail);
  return (
    /execution context was destroyed|cannot find context with specified id/i.test(
      detail,
    ) ||
    /自定义模型服务异常/.test(detail) ||
    /page\.evaluate/i.test(detail)
  );
}

async function recoverTabbitChatPage(page) {
  try {
    await page.goto(TABBIT_CHAT_URL, {
      waitUntil: "domcontentloaded",
      timeout: 60_000,
    });
  } catch {
    // Best effort; the readiness wait below is also best effort.
  }

  try {
    await waitForTabbitPageReady(page);
  } catch {
    // A retried send will surface the failure if the page is still unusable.
  }
}

async function sendUiWithRecovery(page, sender, sendOptions) {
  const attempt = async () => {
    try {
      return await sender(page, sendOptions);
    } catch (error) {
      // A throw here (page.goto timeout, destroyed context) used to escape the whole session.
      console.error(`[tabbit-ui] send threw: ${serializeError(error)}`);
      return {
        ok: false,
        error: "upstream_error",
        detail: serializeError(error),
        source: "ui_fallback",
      };
    }
  };
  let result = await attempt();
  if (isUiPageFailure(result)) {
    const body = await page
      .evaluate(() => (document.body?.innerText || "").replace(/\s+/g, " ").slice(0, 300))
      .catch(() => "");
    console.warn(
      `[tabbit-ui] page failure: ${cleanText(result.detail).slice(0, 300)} | page=${body}`,
    );
    await recoverTabbitChatPage(page);
    result = await attempt();
  }
  return result;
}

function sanitizeUiFailure(result) {
  if (!isUiPageFailure(result)) {
    return result;
  }

  return {
    ...result,
    detail:
      "Tabbit 网页通道异常（页面刷新导致执行上下文销毁，或页面显示“自定义模型服务异常”）。网关已尝试恢复页面并重试；请稍后再试。若持续出现，重启网关以恢复直连通道。",
  };
}

export function isTabbitModelUnavailableText(value) {
  const text = cleanText(value);
  return Boolean(
    /\[492\]/i.test(text) ||
      /欢迎使用\s*Tabbit\s*浏览器/i.test(text) ||
      /免费使用最全最先进的模型/i.test(text) ||
      /AI\s*服务.*不可用/i.test(text) ||
      /暂时不可用/i.test(text) ||
      /稍后重试/i.test(text) ||
      /Unable to process this request at the moment\.?/i.test(text),
  );
}

function isTransientUiStatus(value) {
  const text = cleanText(value);
  return Boolean(
    /^(?:文件上传中|正在上传|上传中|Uploading(?: files?)?|Processing attachment)[.…。\s]*$/i.test(
      text,
    ),
  );
}

async function prepareUiChatPage(page) {
  try {
    // `commit` resolves before the SPA router can redirect `/chat/new` to its active session;
    // waiting for `domcontentloaded` turns that redirect into a spurious Navigation-interrupted.
    await page.goto(TABBIT_CHAT_URL, {
      waitUntil: "commit",
      timeout: 60_000,
    });
  } catch (error) {
    if (
      !/interrupted by another navigation|ERR_ABORTED|frame was detached/i.test(
        serializeError(error),
      )
    ) {
      throw error;
    }
    // The app redirected while we navigated; the composer wait below decides whether it is usable.
  }
  await waitForTabbitPageReady(page);
  await page.waitForSelector('[data-chip-editor="true"]', {
    state: "visible",
    timeout: 30_000,
  });
}

async function selectUiModel(page, selectedModel) {
  const modelButton = page
    .locator('button[aria-haspopup="dialog"]')
    .filter({ hasText: /\S/ })
    .last();
  await modelButton.waitFor({ state: "visible", timeout: 30_000 });
  const currentModel = cleanText(await modelButton.innerText()).split("\n")[0];
  if (currentModel === selectedModel) {
    return;
  }

  await modelButton.click();
  await page.waitForSelector('[role="option"] [data-model-selector-model-name]', {
    state: "visible",
    timeout: 15_000,
  });
  const selected = await page.evaluate((modelName) => {
    const options = Array.from(document.querySelectorAll('[role="option"]'));
    const option = options.find(
      (candidate) =>
        candidate
          .querySelector("[data-model-selector-model-name]")
          ?.textContent?.trim() === modelName,
    );
    if (!option) {
      return false;
    }
    option.click();
    return true;
  }, selectedModel);
  if (!selected) {
    throw new Error(`Unable to select Tabbit model '${selectedModel}' in the UI.`);
  }

  await page.waitForFunction(
    (modelName) =>
      Array.from(
        document.querySelectorAll('button[aria-haspopup="dialog"]'),
      ).some(
        (element) =>
          element.innerText?.trim().split("\n")[0] === modelName,
      ),
    selectedModel,
    { timeout: 15_000 },
  );
}

const THINKING_EFFORT_LABEL = {
  low: "低",
  minimal: "低",
  none: "低",
  medium: "中",
  high: "高",
  xhigh: "超高",
  max: "最高",
};

function normalizeThinkingEffort(value) {
  const text = typeof value === "string" ? value.trim().toLowerCase() : "";
  if (!text) {
    return "";
  }

  if (["auto", "default", "enabled", "adaptive"].includes(text)) {
    return "";
  }

  if (["none", "off", "disabled", "minimal"].includes(text)) {
    return "low";
  }

  if (["low", "medium", "high", "xhigh", "max"].includes(text)) {
    return text;
  }

  const budget = Number(text);
  if (Number.isFinite(budget) && budget > 0) {
    if (budget <= 1024) return "low";
    if (budget <= 4096) return "medium";
    if (budget <= 16384) return "high";
    return "max";
  }

  return "";
}

async function closeUiModelMenu(page) {
  for (let attempt = 0; attempt < 2; attempt += 1) {
    const open = await page.evaluate(() =>
      Boolean(document.querySelector('[data-home-composer-menu="model"]')),
    );
    if (!open) {
      return;
    }
    await page.keyboard.press("Escape");
    await page.waitForTimeout(120);
  }

  const stillOpen = await page.evaluate(() =>
    Boolean(document.querySelector('[data-home-composer-menu="model"]')),
  );
  if (!stillOpen) {
    return;
  }

  const modelButton = page
    .locator('button[aria-haspopup="dialog"]')
    .filter({ hasText: /\S/ })
    .last();
  await modelButton.click().catch(() => {});
  await page.waitForTimeout(120);
}

async function applyUiThinking(page, modelName, effort) {
  const targetEffort =
    normalizeThinkingEffort(effort) ||
    normalizeThinkingEffort(process.env.TABBIT_DEFAULT_THINKING || "");
  if (!targetEffort) {
    return { applied: false, reason: "no-effort" };
  }

  const modelButton = page
    .locator('button[aria-haspopup="dialog"]')
    .filter({ hasText: /\S/ })
    .last();
  await modelButton.waitFor({ state: "visible", timeout: 30_000 });

  const buttonText = (await modelButton.innerText())
    .replace(/\s+/g, " ")
    .trim();
  const currentLabel =
    buttonText.match(/(最高|超高|低|中|高)$/)?.[1] || "";
  const expectedLabel = THINKING_EFFORT_LABEL[targetEffort] || "";
  if (expectedLabel && currentLabel === expectedLabel) {
    return {
      applied: false,
      reason: "already",
      effort: targetEffort,
      label: currentLabel,
    };
  }

  await modelButton.click();
  const row = page.locator(
    `[role="option"][data-model-selector-hover-card-id="${modelName}"]`,
  );
  await row.waitFor({ state: "visible", timeout: 15_000 });
  await row.scrollIntoViewIfNeeded().catch(() => {});
  await row.hover();
  await page
    .locator(
      '[data-model-selector-thinking-content] input[aria-label="思考强度"]',
    )
    .waitFor({ state: "attached", timeout: 3_000 });

  const result = await page.evaluate(
    ({ targetEffort }) => {
      const clean = (value) => (value || "").replace(/\s+/g, " ").trim();
      const card = Array.from(
        document.querySelectorAll("[data-radix-popper-content-wrapper]"),
      ).find((element) => clean(element.innerText).includes("思考强度"));
      const input = card?.querySelector('input[aria-label="思考强度"]');
      if (!input) {
        return { ok: false, reason: "range-missing" };
      }

      const min = Number(input.getAttribute("min") || 0);
      const max = Number(input.getAttribute("max") || 0);
      const rank =
        { low: 0, minimal: 0, none: 0, medium: 1, high: 2, xhigh: 3, max: 4 }[
          targetEffort
        ] ?? 0;
      const index = Math.max(
        min,
        Math.min(max, Math.round(min + (max - min) * (rank / 4))),
      );

      if (Number(input.value) !== index) {
        const setter = Object.getOwnPropertyDescriptor(
          HTMLInputElement.prototype,
          "value",
        ).set;
        setter.call(input, String(index));
        input.dispatchEvent(new Event("input", { bubbles: true }));
        input.dispatchEvent(new Event("change", { bubbles: true }));
      }

      return {
        ok: true,
        index,
        min,
        max,
        valueText: clean(input.getAttribute("aria-valuetext")),
      };
    },
    { targetEffort },
  );

  const verified = await page.evaluate((modelName) => {
    const clean = (value) => (value || "").replace(/\s+/g, " ").trim();
    const card = Array.from(
      document.querySelectorAll("[data-radix-popper-content-wrapper]"),
    ).find((element) => clean(element.innerText).includes("思考强度"));
    const input = card?.querySelector('input[aria-label="思考强度"]');
    const rowElement = Array.from(
      document.querySelectorAll('[role="option"]'),
    ).find(
      (element) =>
        element.getAttribute("data-model-selector-hover-card-id") === modelName,
    );
    return {
      valueText: clean(input?.getAttribute("aria-valuetext")),
      label: clean(
        rowElement?.querySelector("[data-model-selector-thinking-label]")
          ?.innerText,
      ),
    };
  }, modelName);

  await closeUiModelMenu(page);
  return {
    applied: Boolean(result.ok),
    effort: targetEffort,
    ...result,
    ...verified,
  };
}

async function readUiAssistantSnapshot(page, baseline = null) {
  return page.evaluate((baseline) => {
    // A reused session already lists older answers; ignore everything that predates this send,
    // otherwise a complete old card would be returned as this request's answer immediately.
    const baselineIds = new Set(baseline?.ids || []);
    const baselineCount = Number(baseline?.count || 0);
    const assistants = Array.from(
      document.querySelectorAll('[data-message-type="assistant"]'),
    ).filter((node, index) => {
      const id = node.getAttribute("data-message-id");
      if (id) {
        return !baselineIds.has(id);
      }
      return index >= baselineCount;
    });
    const assistant = assistants[assistants.length - 1];
    if (!assistant) {
      return null;
    }
    const renderer = Array.from(
      assistant.querySelectorAll(".markdown-renderer"),
    ).find(
      (node) =>
        !node.closest("[data-thinking-content]") &&
        !node.closest('[data-expandable-id^="thinking-"]'),
    );
    const actionBar = assistant.querySelector(
      '[data-message-action-bar="true"]',
    );

    // The rendered DOM loses Markdown fences: a code block becomes a <pre> with no
    // backticks, so a long answer read through innerText arrives as bare text. Rebuild the
    // fences (and inline code) from a detached, laid-out clone before reading innerText.
    const markdownFrom = (root) => {
      if (!root) {
        return "";
      }
      const holder = document.createElement("div");
      holder.setAttribute("aria-hidden", "true");
      holder.style.cssText =
        "position:absolute;left:-100000px;top:0;width:900px;height:auto;overflow:visible;white-space:normal;pointer-events:none;";
      holder.appendChild(root.cloneNode(true));
      document.body.appendChild(holder);
      try {
        holder.querySelectorAll("pre").forEach((pre) => {
          const code = pre.querySelector("code") || pre;
          const classes = `${pre.className || ""} ${code.className || ""}`;
          const match = /(?:language-|lang-)([A-Za-z0-9_+#.-]+)/.exec(classes);
          const body = (code.textContent || "").replace(/\s+$/, "");
          const block = document.createElement("div");
          block.style.whiteSpace = "pre-wrap";
          block.textContent = `\n\`\`\`${match ? match[1] : ""}\n${body}\n\`\`\`\n`;
          pre.replaceWith(block);
        });
        holder.querySelectorAll("code").forEach((code) => {
          const body = code.textContent || "";
          if (!body || body.includes("\n") || body.includes("`")) {
            return;
          }
          code.replaceWith(document.createTextNode(`\`${body}\``));
        });
        return (holder.innerText || "").trim();
      } finally {
        holder.remove();
      }
    };

    return {
      complete: Boolean(
        actionBar && !actionBar.classList.contains("pointer-events-none"),
      ),
      id: assistant.getAttribute("data-message-id") || null,
      idle: Boolean(document.querySelector("#ChatSendButton")),
      rawText: (assistant.innerText || "").trim(),
      text: markdownFrom(renderer),
    };
  }, baseline);
}

async function injectUiAttachments(page, attachments) {
  const editor = page.locator('[data-chip-editor="true"]');
  await editor.waitFor({ state: "visible", timeout: 30_000 });

  let expectedChips = await page.evaluate(
    () =>
      document.querySelectorAll('[data-chip-editor="true"] [data-chip-type]')
        .length,
  );

  let completedUploads = 0;
  let injectedFiles = 0;
  const onResponse = (response) => {
    try {
      if (
        /\/api\/v0\/cos\/complete-upload/.test(response.url()) &&
        response.ok()
      ) {
        completedUploads += 1;
      }
    } catch {
      // Ignore malformed response events.
    }
  };
  page.on("response", onResponse);

  try {
    for (const attachment of attachments) {
      if (!attachment?.bytes) {
        return {
          ok: false,
          detail: `Attachment '${attachment?.filename || "attachment"}' has no upload bytes.`,
        };
      }

      const filename = attachment.filename || "attachment";
      expectedChips += 1;

      const mimeType = attachment.mimeType || "application/octet-stream";
      const buffer = Buffer.from(attachment.bytes, "base64");
      const chipShows = () =>
        page.evaluate(
          ({ expected, filename }) => {
            const editorEl = document.querySelector('[data-chip-editor="true"]');
            if (!editorEl) {
              return false;
            }
            const chipCount = editorEl.querySelectorAll("[data-chip-type]").length;
            const compact = (value) => (value || "").replace(/\s+/g, "");
            const titled = Array.from(
              editorEl.querySelectorAll("[data-chip-type], [title]"),
            ).some((node) => {
              const title = node.getAttribute("title") || "";
              const text = compact(node.textContent);
              return (
                title === filename ||
                title.includes(filename) ||
                (text && text.includes(compact(filename)))
              );
            });
            return chipCount >= expected || titled;
          },
          { expected: expectedChips, filename },
        );

      let attached = false;
      try {
        // The composer mounts its hidden file input only after the reference menu is opened.
        // Never synthesize a ClipboardEvent paste here: Tabbit Browser closes the tab when a
        // script-created paste carries a File, which kills the whole Playwright context.
        let input = page.locator('input[type="file"]').last();
        if ((await input.count()) === 0) {
          const addButton = page
            .locator('button[aria-label="添加引用内容"]')
            .last();
          if ((await addButton.count()) > 0) {
            await addButton.click().catch(() => {});
            await page.waitForTimeout(500);
          }
          input = page.locator('input[type="file"]').last();
        }

        if ((await input.count()) > 0) {
          await input.setInputFiles({ name: filename, mimeType, buffer });
          await page.waitForFunction(
            ({ expected, filename }) => {
              const editorEl = document.querySelector('[data-chip-editor="true"]');
              if (!editorEl) {
                return false;
              }
              const chipCount = editorEl.querySelectorAll("[data-chip-type]").length;
              const compact = (value) => (value || "").replace(/\s+/g, "");
              const titled = Array.from(
                editorEl.querySelectorAll("[data-chip-type], [title]"),
              ).some((node) => {
                const title = node.getAttribute("title") || "";
                const text = compact(node.textContent);
                return (
                  title === filename ||
                  title.includes(filename) ||
                  (text && text.includes(compact(filename)))
                );
              });
              return chipCount >= expected || titled;
            },
            { expected: expectedChips, filename },
            { timeout: 60_000 },
          );
          attached = true;
        }
      } catch (error) {
        console.warn(
          `[tabbit-attach] file input path failed for ${filename}: ${serializeError(error)}`,
        );
      }

      if (!attached) {
        try {
          const uploadItem = page
            .getByText("上传本地文件", { exact: true })
            .last();
          if ((await uploadItem.count()) > 0) {
            const chooserPromise = page
              .waitForEvent("filechooser", { timeout: 5000 })
              .catch(() => null);
            await uploadItem.click().catch(() => {});
            const chooser = await chooserPromise;
            if (chooser) {
              await chooser.setFiles({ name: filename, mimeType, buffer });
              await page.waitForFunction(
                ({ expected, filename }) => {
                  const editorEl = document.querySelector('[data-chip-editor="true"]');
                  if (!editorEl) {
                    return false;
                  }
                  const chipCount = editorEl.querySelectorAll("[data-chip-type]").length;
                  const compact = (value) => (value || "").replace(/\s+/g, "");
                  const titled = Array.from(
                    editorEl.querySelectorAll("[data-chip-type], [title]"),
                  ).some((node) => {
                    const title = node.getAttribute("title") || "";
                    const text = compact(node.textContent);
                    return (
                      title === filename ||
                      title.includes(filename) ||
                      (text && text.includes(compact(filename)))
                    );
                  });
                  return chipCount >= expected || titled;
                },
                { expected: expectedChips, filename },
                { timeout: 60_000 },
              );
              attached = true;
            }
          }
        } catch (error) {
          console.warn(
            `[tabbit-attach] file chooser path failed for ${filename}: ${serializeError(error)}`,
          );
        }
      }

      if (!attached && completedUploads > injectedFiles) {
        // The upload finished even though the composer rendered no chip.
        attached = true;
      }

      if (!attached) {
        const snapshot = await page
          .evaluate(() => {
            const editorEl = document.querySelector('[data-chip-editor="true"]');
            return editorEl ? editorEl.outerHTML.slice(0, 600) : "no composer";
          })
          .catch(() => "composer unreadable");
        console.warn(
          `[tabbit-attach] ${filename} still missing after fallbacks; chip=${await chipShows().catch(() => false)} composer=${snapshot}`,
        );
        return {
          ok: false,
          detail: `Attachment '${filename}' was not attached in time.`,
        };
      }

      injectedFiles += 1;
    }

    const uploadDeadline = Date.now() + 180_000;
    while (completedUploads < attachments.length && Date.now() < uploadDeadline) {
      await page.waitForTimeout(200);
    }

    if (completedUploads < attachments.length) {
      return {
        ok: false,
        detail: "Tabbit did not finish uploading the attachments in time.",
      };
    }

    // Let the composer settle after the upload completes.
    await page.waitForTimeout(800);
    return { ok: true };
  } finally {
    page.off("response", onResponse);
  }
}

async function sendUsingPageUi(
  page,
  { prompt, selectedModel, timeoutMs, onDelta, attachments = [], effort = "" },
) {
  try {
    await prepareUiChatPage(page);
    const loginState = await readLoginState(page);
    const loginFailure = diagnoseLoginState(loginState, selectedModel, prompt);
    if (loginFailure) {
      return { ...loginFailure, source: "ui_fallback" };
    }

    await selectUiModel(page, selectedModel);
    try {
      const thinking = await applyUiThinking(page, selectedModel, effort);
      if (thinking) {
        console.log(
          `[tabbit-thinking] model=${selectedModel} effort=${thinking.effort || effort || ""} applied=${Boolean(thinking.applied)} reason=${thinking.reason || ""} label=${thinking.label || ""}`,
        );
      }
    } catch (error) {
      console.warn(
        `[tabbit-thinking] apply failed for ${selectedModel}: ${serializeError(error)}`,
      );
    }
    const editor = page.locator('[data-chip-editor="true"]');
    // Attach first: a composer already holding a long agent prompt swallows the file paste,
    // and `fill` after the chips would wipe them. Text goes in at the caret instead.
    if (attachments.length > 0) {
      const injection = await injectUiAttachments(page, attachments);
      if (!injection.ok) {
        return {
          ok: false,
          error: "invalid_request",
          detail: injection.detail,
          source: "ui_fallback",
        };
      }
      await editor.click();
      await page.keyboard.insertText(prompt);
    } else {
      await editor.fill(prompt);
    }

    await page.waitForFunction(
      () =>
        document
          .querySelector("#ChatSendButton")
          ?.getAttribute("data-send-blocked") !== "true",
      null,
      { timeout: 15_000 },
    );
    const baseline = await page
      .evaluate(() => {
        const nodes = Array.from(
          document.querySelectorAll('[data-message-type="assistant"]'),
        );
        return {
          count: nodes.length,
          ids: nodes
            .map((node) => node.getAttribute("data-message-id"))
            .filter(Boolean),
        };
      })
      .catch(() => ({ count: 0, ids: [] }));
    await page.locator("#ChatSendButton").click();

    const deadline = Date.now() + timeoutMs;
    let emittedText = "";
    let latestSnapshot = null;
    while (Date.now() < deadline) {
      const snapshot = await readUiAssistantSnapshot(page, baseline);
      if (snapshot) {
        latestSnapshot = snapshot;
        if (snapshot.text && snapshot.text !== emittedText) {
          const delta = snapshot.text.startsWith(emittedText)
            ? snapshot.text.slice(emittedText.length)
            : snapshot.text;
          emittedText = snapshot.text;
          if (delta && typeof onDelta === "function") {
            onDelta(delta);
          }
        }

        if (
          snapshot.complete &&
          !isTransientUiStatus(snapshot.text) &&
          !isTransientUiStatus(snapshot.rawText)
        ) {
          const detail = snapshot.text || snapshot.rawText;
          if (isTabbitModelUnavailableText(detail)) {
            return {
              ok: false,
              error: "model_unavailable",
              detail,
              errorCodes: [492],
              partialText: snapshot.text,
              source: "ui_fallback",
            };
          }
          if (snapshot.text) {
            return {
              ok: true,
              text: snapshot.text,
              source: "ui_fallback",
            };
          }
          if (
            snapshot.rawText &&
            !/^(思考中|Thinking|Generating)[.….]*$/i.test(snapshot.rawText)
          ) {
            return {
              ok: false,
              error: "chatFinished_without_text",
              detail: snapshot.rawText,
              source: "ui_fallback",
            };
          }
        }

        if (
          snapshot.idle &&
          !snapshot.text &&
          snapshot.rawText &&
          !isTransientUiStatus(snapshot.rawText) &&
          !/^(思考中|Thinking|Generating)[.….]*$/i.test(snapshot.rawText)
        ) {
          return {
            ok: false,
            error: "model_unavailable",
            detail: snapshot.rawText,
            partialText: "",
            source: "ui_fallback",
          };
        }
      }
      await page.waitForTimeout(100);
    }

    return {
      ok: false,
      error: "timeout",
      detail: `Timed out after ${timeoutMs}ms waiting for the Tabbit UI response.`,
      partialText: latestSnapshot?.text || "",
      source: "ui_fallback",
    };
  } catch (error) {
    return {
      ok: false,
      error: /timeout/i.test(serializeError(error)) ? "timeout" : "send_threw",
      detail: serializeError(error),
      source: "ui_fallback",
    };
  }
}

function randomReferenceId() {
  return `${Date.now() + Math.floor(Math.random() * 1_000_000)}`;
}

export function attachmentUploadResultToReference(
  attachment,
  uploadResult,
  referenceHelpers = null,
) {
  const fileId = cleanText(
    uploadResult?.fileId ||
      uploadResult?.file_id ||
      uploadResult?.id ||
      uploadResult?.path,
  );
  if (!fileId) {
    throw new Error(
      `Tabbit upload did not return a file id for '${attachment?.filename || "attachment"}'.`,
    );
  }

  const title = cleanText(
    uploadResult?.fileName ||
      uploadResult?.filename ||
      uploadResult?.name ||
      attachment?.filename,
  );
  const url = cleanText(uploadResult?.url || uploadResult?.fileUrl || "");

  if (attachment?.kind === "image" && typeof referenceHelpers?.rf === "function") {
    const reference = referenceHelpers.rf(title, url, fileId);
    return attachment.sourceUrl
      ? { ...reference, sourceUrl: attachment.sourceUrl }
      : reference;
  }

  if (attachment?.kind !== "image" && typeof referenceHelpers?.vT === "function") {
    return referenceHelpers.vT(title, fileId);
  }

  if (attachment?.kind === "image") {
    return {
      id: randomReferenceId(),
      type: "image",
      title,
      content: url,
      favicon: "",
      path: fileId,
      ...(attachment.sourceUrl ? { sourceUrl: attachment.sourceUrl } : {}),
    };
  }

  return {
    id: randomReferenceId(),
    type: "document",
    title,
    content: "",
    path: fileId,
  };
}

export async function putPresignedUpload({
  presignedUrl,
  bytes,
  mimeType,
  fetchImpl = globalThis.fetch,
}) {
  if (typeof fetchImpl !== "function") {
    throw new Error("Node fetch is unavailable for Tabbit attachment upload.");
  }

  if (!cleanText(presignedUrl)) {
    throw new Error("Tabbit upload did not return a presigned upload URL.");
  }

  if (!bytes) {
    throw new Error("Attachment has no upload bytes.");
  }

  const response = await fetchImpl(presignedUrl, {
    method: "PUT",
    body: Buffer.from(bytes, "base64"),
    headers: {
      "Content-Type": mimeType || "application/octet-stream",
    },
  });

  if (!response?.ok) {
    throw new Error(
      `Tabbit COS upload failed: HTTP ${response?.status || "error"} ${
        response?.statusText || ""
      }`.trim(),
    );
  }

  return { success: true };
}

function buildRouteAttempts(routePlan, catalogBundle) {
  if (routePlan.kind === "priority_chain" || !ROUTE_FALLBACK) {
    return routePlan.attempts;
  }

  const primaryId = routePlan.attempts[0]?.gatewayModelId;
  const fallbackAttempts = priorityRouteAttempts(catalogBundle).filter(
    (attempt) => attempt.gatewayModelId !== primaryId,
  );

  return [...routePlan.attempts, ...fallbackAttempts];
}

async function createBridge() {
  const profile = await prepareLabProfile({
    sourceUserDataDir: TABBIT_USER_DATA_DIR,
    labProfileDir: LAB_PROFILE_DIR,
  });

  const context = await launchTabbitSession(profile.labProfileDir);

  // A profile cloned while the user's browser is open can be missing the extension token.
  // Pull the live browser's Tabbit cookies once at startup; no page load is needed for this.
  try {
    await syncTabbitCookiesFromLocalAgent(context);
  } catch {
    // Best effort; a 401 during a request triggers the same sync again.
  }

  const bridge = {
    context,
    page: null,
    profile,
  };

  const browser = context.browser();
  if (browser) {
    browser.on("disconnected", () => {
      console.warn("[tabbit-bridge] browser disconnected");
    });
  }
  context.on("page", (page) => {
    page.on("crash", () => console.warn("[tabbit-bridge] page crashed"));
    page.on("close", () => console.warn(`[tabbit-bridge] page closed (remaining=${context.pages().length})`));
  });
  context.on("close", () => {
    console.warn("[tabbit-bridge] context closed");
    if (bridgePromise) {
      bridgePromise = null;
    }
  });

  return bridge;
}

async function ensureBridge() {
  if (!bridgePromise) {
    bridgePromise = createBridge();
  }

  try {
    return await bridgePromise;
  } catch (error) {
    bridgePromise = null;
    throw error;
  }
}

async function ensureChatPage(bridge) {
  let { page } = bridge;
  if (!page || page.isClosed()) {
    if (!chatPagePromise) {
      chatPagePromise = (async () => {
        const nextPage = await openPage(bridge.context, TABBIT_CHAT_URL);
        await waitForTabbitPageReady(nextPage);
        bridge.page = nextPage;
        return nextPage;
      })().finally(() => {
        chatPagePromise = null;
      });
    }

    return chatPagePromise;
  }

  await waitForTabbitPageReady(page);
  return page;
}

function loginFlagsFromState(loginState) {
  const direct = loginState?.loginState;
  const nested = direct?.loginState;
  const flags =
    nested && typeof nested === "object"
      ? nested
      : direct && typeof direct === "object"
        ? direct
        : loginState;
  return Boolean(flags?.isLoggedIn || flags?.hasToken);
}

export async function ensureLiveSessionCookies(
  bridge,
  page,
  { force = false, syncCookies = syncTabbitCookiesFromLocalAgent } = {},
) {
  if (force) {
    // A direct-API login_required proves the cookies already in the context are rejected, even
    // when the cloned profile still shows a stale token. Re-pull the live browser's cookies —
    // bypassing the cached result and the signed-in gate — so the retry's forced header refresh
    // can actually succeed instead of staying 401 until the whole gateway is restarted.
    return syncCookies(bridge.context);
  }
  if (bridge.sessionCookiesPromise) {
    return bridge.sessionCookiesPromise;
  }
  bridge.sessionCookiesPromise = (async () => {
    let alreadySignedIn = false;
    try {
      alreadySignedIn = loginFlagsFromState(
        (await readLoginState(page)).loginState,
      );
    } catch {
      // A cookie transfer can still recover a fresh or partially copied profile.
    }
    if (alreadySignedIn) {
      return 0;
    }

    const copied = await syncCookies(bridge.context);
    if (copied > 0) {
      await page.reload({ waitUntil: "domcontentloaded", timeout: 60_000 });
      await waitForTabbitPageReady(page);
    }
    return copied;
  })();
  try {
    return await bridge.sessionCookiesPromise;
  } catch {
    return 0;
  }
}

async function readLoginState(page) {
  // The Tabbit SPA can navigate right after it looks ready (auth/model refresh), destroying the
  // execution context. A single re-evaluate after the page settles keeps the session alive.
  return evaluateTabbitPageWithNavigationRetry(page, async () => {
    const tabSignin = globalThis.chrome?.tabSignin;
    const hasTabSignin = Boolean(
      tabSignin && typeof tabSignin.getLoginState === "function",
    );
    const loginState =
      hasTabSignin
        ? await tabSignin.getLoginState()
        : null;
    const bodyText = document.body?.innerText || "";

    return {
      loginState,
      hasTabSignin,
      hasBrowserGateMessage:
        /欢迎使用\s*Tabbit\s*浏览器/i.test(bodyText) ||
        /免费使用最全最先进的模型/i.test(bodyText),
      hasComposer: Boolean(
        document.querySelector(
          "textarea, [contenteditable='true'], [data-chip-editor='true'], input[type='text']",
        ),
      ),
      isLoginPage: /\/login(?:\/|$)/i.test(location.pathname),
      url: location.href,
      title: document.title,
    };
  });
}

function loginStateFlags(loginState) {
  const direct = loginState?.loginState;
  const nested = direct?.loginState;
  return nested && typeof nested === "object" ? nested : direct;
}

function isLoggedOut(loginState) {
  const flags = loginStateFlags(loginState);
  if (!flags || !(flags.isLoggedIn === false && flags.hasToken === false)) {
    return false;
  }
  // `chrome.tabSignin.getLoginState()` can report stale flags (for example while
  // localDataMergeRequired is true) even though the runtime profile's cookies are valid and
  // the chat composer is rendered. Only call it logged out when the page itself is unusable.
  if (
    loginState?.hasComposer &&
    !loginState?.isLoginPage &&
    !loginState?.hasBrowserGateMessage
  ) {
    return false;
  }
  return true;
}

function promptDiagnostics(prompt) {
  const text = typeof prompt === "string" ? prompt : "";
  if (!text) {
    return "";
  }

  const diagnostics = [
    `Prompt diagnostics: ${text.length} characters were sent to Tabbit. Agent clients can include hidden system and context text even when the visible user message is short.`,
  ];

  if (text.length > LARGE_AGENT_PROMPT_CHARS) {
    diagnostics.push(
      "This exceeds Tabbit's observed 20500-character prompt limit. Tabbit2API normally compacts agent context before sending; if this still appears after a minimal `/v1/responses` request succeeds, reduce the current user input, attachment metadata, tool schemas, or recent conversation context.",
    );
  }

  return diagnostics.join(" ");
}

function appendPromptDiagnostics(detail, prompt) {
  const diagnostic = promptDiagnostics(prompt);
  const message = cleanText(detail);
  if (!diagnostic || message.includes("Prompt diagnostics:")) {
    return message;
  }

  return `${message}\n\n${diagnostic}`;
}

export function diagnoseLoginState(loginState, requestedModelAlias, prompt) {
  if (loginState?.isLoginPage) {
    return {
      ok: false,
      error: "login_required",
      detail: appendPromptDiagnostics(
        "The local Tabbit runtime page is on the login page even though cached browser state may still contain a token. Close all Tabbit windows, then run `tabbit2api-rust login --refresh` and complete sign-in in the login window.",
        prompt,
      ),
      requestedModelAlias,
      attemptedModels: [],
      fallbackHappened: false,
    };
  }

  if (!loginState?.hasTabSignin) {
    return {
      ok: false,
      error: "login_required",
      detail: appendPromptDiagnostics(
        "Tabbit sign-in state is not available in the runtime page. Close all Tabbit windows, then run `tabbit2api-rust login --refresh` and sign in once inside the login browser window.",
        prompt,
      ),
      requestedModelAlias,
      attemptedModels: [],
      fallbackHappened: false,
    };
  }

  if (loginState.hasBrowserGateMessage) {
    return {
      ok: false,
      error: "login_required",
      detail: appendPromptDiagnostics(
        "Tabbit returned the browser sign-in gate in the runtime page. Close all Tabbit windows, then run `tabbit2api-rust login --refresh` so Tabbit2API can refresh its local runtime profile.",
        prompt,
      ),
      requestedModelAlias,
      attemptedModels: [],
      fallbackHappened: false,
    };
  }

  if (isLoggedOut(loginState)) {
    return {
      ok: false,
      error: "login_required",
      detail: appendPromptDiagnostics(
        "The local Tabbit runtime profile is not logged in. Run `tabbit2api-rust login --refresh` and sign in once inside the login browser window.",
        prompt,
      ),
      requestedModelAlias,
      attemptedModels: [],
      fallbackHappened: false,
    };
  }

  return null;
}

async function sendUsingPageModule(
  page,
  { prompt, selectedModel, timeoutMs, models, onDelta, attachments = [] },
) {
  const streamId = `tabbit-stream-${Date.now()}-${++streamSequence}`;
  const uploadBridgeName = `tabbit-upload-${Date.now()}-${streamSequence}`;
  if (onDelta) {
    await page.exposeFunction(streamId, (payload) => {
      if (payload && typeof payload.delta === "string" && payload.delta) {
        onDelta(payload.delta);
      }
    });
  }

  await page.exposeFunction(uploadBridgeName, async (payload) => {
    try {
      await putPresignedUpload(payload || {});
      return { success: true };
    } catch (error) {
      return {
        success: false,
        error: serializeError(error),
      };
    }
  });

  try {
    return await page.evaluate(
      async ({
      prompt,
      selectedModel,
      timeoutMs,
      models,
      streamBridgeName,
      uploadBridgeName,
      attachments,
      }) => {
      function captureWebpackRequire() {
        let runtime = null;
        self.webpackChunk_N_E.push([
          [Symbol("tabbit-gateway-bridge")],
          {},
          (require) => {
            runtime = require;
          },
        ]);

        if (!runtime) {
          throw new Error("Unable to capture Tabbit webpack runtime.");
        }

        return runtime;
      }

      function stringifyDetail(detail) {
        if (typeof detail === "string") {
          return detail;
        }

        try {
          return JSON.stringify(detail);
        } catch {
          return String(detail);
        }
      }

      function summarizeFailure(args) {
        return args.map((value) => stringifyDetail(value)).join(" | ");
      }

      function cleanText(value) {
        return typeof value === "string" ? value.trim() : "";
      }

      function bytesFromBase64(base64) {
        const binary = atob(base64 || "");
        const bytes = new Uint8Array(binary.length);
        for (let index = 0; index < binary.length; index += 1) {
          bytes[index] = binary.charCodeAt(index);
        }
        return bytes;
      }

      function withTimeout(promise, timeout, label) {
        let timer;
        const timeoutPromise = new Promise((_, reject) => {
          timer = setTimeout(() => {
            reject(new Error(`${label} timed out after ${timeout}ms.`));
          }, timeout);
        });

        return Promise.race([promise, timeoutPromise]).finally(() => {
          clearTimeout(timer);
        });
      }

      function resolveReferenceHelpers(runtime) {
        for (const moduleId of [53045, 45677]) {
          try {
            const candidate = runtime(moduleId);
            if (
              typeof candidate?.rf === "function" ||
              typeof candidate?.vT === "function"
            ) {
              return candidate;
            }
          } catch {
            // Module ids change between Tabbit Web builds.
          }
        }

        return null;
      }

      function resolveCosUploadApi(runtime) {
        try {
          const candidate = runtime(93703);
          if (
            typeof candidate?.Kh === "function" &&
            typeof candidate?.dd === "function"
          ) {
            return candidate;
          }
        } catch {
          // Fall back to the browser-side upload helper.
        }

        return null;
      }

      function resolveSendMessage(runtime) {
        for (const moduleId of [51523, 187]) {
          try {
            const candidate = runtime(moduleId);
            if (typeof candidate?._z === "function") {
              return candidate._z;
            }
          } catch {
            // Module ids change between Tabbit Web builds.
          }
        }

        const requiredSignals = [
          "selectedModels",
          "setMessages",
          "startGenerating",
          "stopGenerating",
          "onChatFinish",
          "onFailed",
          "useDirectApi",
        ];
        for (const moduleId of Object.keys(runtime.m || {})) {
          let candidate;
          try {
            candidate = runtime(moduleId);
          } catch {
            continue;
          }
          if (!candidate || typeof candidate !== "object") {
            continue;
          }
          for (const value of Object.values(candidate)) {
            if (typeof value !== "function") {
              continue;
            }
            let source = "";
            try {
              source = Function.prototype.toString.call(value);
            } catch {
              continue;
            }
            if (requiredSignals.every((signal) => source.includes(signal))) {
              return value;
            }
          }
        }

        throw new Error("Unable to find Tabbit sendMessage function.");
      }

      function resolveModes(runtime) {
        for (const [moduleId, exportKey] of [
          [32386, "R7"],
          [86220, "R7"],
          [81487, "R"],
        ]) {
          try {
            const candidate = runtime(moduleId)?.[exportKey];
            if (candidate?.ASK === "ask") {
              return candidate;
            }
          } catch {
            // Module ids change between Tabbit Web builds.
          }
        }

        for (const moduleId of Object.keys(runtime.m || {})) {
          let candidate;
          try {
            candidate = runtime(moduleId);
          } catch {
            continue;
          }
          if (!candidate || typeof candidate !== "object") {
            continue;
          }
          for (const value of Object.values(candidate)) {
            if (
              value &&
              typeof value === "object" &&
              value.ASK === "ask" &&
              value.MULTI_MODEL === "multi_model"
            ) {
              return value;
            }
          }
        }

        throw new Error("Unable to find Tabbit chat mode constants.");
      }

      function uploadResultToReference(attachment, uploadResult, referenceHelpers) {
        const fileId = cleanText(
          uploadResult?.fileId ||
            uploadResult?.file_id ||
            uploadResult?.id ||
            uploadResult?.path,
        );
        if (!fileId) {
          throw new Error(
            `Tabbit upload did not return a file id for '${
              attachment?.filename || "attachment"
            }'.`,
          );
        }

        const title = cleanText(
          uploadResult?.fileName ||
            uploadResult?.filename ||
            uploadResult?.name ||
            attachment?.filename,
        );
        const url = cleanText(uploadResult?.url || uploadResult?.fileUrl || "");

        if (
          attachment?.kind === "image" &&
          typeof referenceHelpers?.rf === "function"
        ) {
          const reference = referenceHelpers.rf(title, url, fileId);
          return attachment.sourceUrl
            ? { ...reference, sourceUrl: attachment.sourceUrl }
            : reference;
        }

        if (
          attachment?.kind !== "image" &&
          typeof referenceHelpers?.vT === "function"
        ) {
          return referenceHelpers.vT(title, fileId);
        }

        if (attachment?.kind === "image") {
          return {
            id: `${Date.now() + Math.floor(Math.random() * 1_000_000)}`,
            type: "image",
            title,
            content: url,
            favicon: "",
            path: fileId,
            ...(attachment.sourceUrl ? { sourceUrl: attachment.sourceUrl } : {}),
          };
        }

        return {
          id: `${Date.now() + Math.floor(Math.random() * 1_000_000)}`,
          type: "document",
          title,
          content: "",
          path: fileId,
        };
      }

      async function uploadAttachmentWithNodeBridge(
        runtime,
        attachment,
        uploadTimeoutMs,
      ) {
        const uploadApi = resolveCosUploadApi(runtime);
        if (!uploadApi || typeof self[uploadBridgeName] !== "function") {
          return null;
        }

        const mimeType = attachment.mimeType || "application/octet-stream";
        const isImage = attachment.kind === "image";
        const presign = await withTimeout(
          uploadApi.Kh(
            isImage ? "image" : "document",
            attachment.filename,
            mimeType,
            isImage,
            isImage ? 1_728_000 : undefined,
          ),
          uploadTimeoutMs,
          `Preparing attachment '${attachment.filename}'`,
        );

        if (!presign?.success || !presign.presignedUrl || !presign.fileId) {
          throw new Error(
            presign?.error ||
              presign?.message ||
              `Tabbit did not return a presigned upload URL for '${attachment.filename}'.`,
          );
        }

        const uploadResult = await withTimeout(
          self[uploadBridgeName]({
            presignedUrl: presign.presignedUrl,
            bytes: attachment.bytes,
            mimeType,
          }),
          uploadTimeoutMs,
          `Uploading attachment '${attachment.filename}'`,
        );

        if (!uploadResult?.success) {
          throw new Error(
            uploadResult?.error ||
              `Tabbit COS upload failed for '${attachment.filename}'.`,
          );
        }

        const complete = await withTimeout(
          uploadApi.dd(presign.fileId),
          uploadTimeoutMs,
          `Completing attachment upload '${attachment.filename}'`,
        );

        if (!complete?.success) {
          throw new Error(
            complete?.error ||
              complete?.message ||
              `Tabbit upload completion failed for '${attachment.filename}'.`,
          );
        }

        return {
          success: true,
          url:
            isImage && presign.downloadUrl
              ? presign.downloadUrl
              : presign.presignedUrl.split("?")[0],
          fileName: attachment.filename,
          fileId: presign.fileId,
        };
      }

      async function uploadAttachments(runtime, attachmentList, uploadTimeoutMs) {
        if (!Array.isArray(attachmentList) || attachmentList.length === 0) {
          return [];
        }

        let uploadFile;
        try {
          uploadFile = runtime(68886).w;
        } catch {
          uploadFile = null;
        }

        const canUseNodeUpload = Boolean(resolveCosUploadApi(runtime));
        if (typeof uploadFile !== "function" && !canUseNodeUpload) {
          throw new Error("Unable to find Tabbit attachment upload function.");
        }

        const referenceHelpers = resolveReferenceHelpers(runtime);

        const references = [];
        for (const attachment of attachmentList) {
          if (!attachment?.bytes) {
            throw new Error(
              `Attachment '${attachment?.filename || "attachment"}' has no upload bytes.`,
            );
          }

          const file = new File([bytesFromBase64(attachment.bytes)], attachment.filename, {
            type: attachment.mimeType || "application/octet-stream",
          });
          let uploadResult;
          let nodeUploadError = null;
          try {
            uploadResult = await uploadAttachmentWithNodeBridge(
              runtime,
              attachment,
              uploadTimeoutMs,
            );
          } catch (error) {
            nodeUploadError = error;
          }

          if (!uploadResult && typeof uploadFile === "function") {
            try {
              uploadResult = await withTimeout(
                uploadFile(file, {
                  fileCategory: attachment.kind === "image" ? "image" : "document",
                }),
                uploadTimeoutMs,
                `Uploading attachment '${attachment.filename}'`,
              );
            } catch (error) {
              if (nodeUploadError) {
                throw nodeUploadError;
              }
              throw error;
            }
          }

          if (!uploadResult && nodeUploadError) {
            throw nodeUploadError;
          }

          if (!uploadResult || uploadResult.success === false) {
            throw new Error(
              uploadResult?.error ||
                uploadResult?.message ||
                `Tabbit upload failed for '${attachment.filename}'.`,
            );
          }

          references.push(
            uploadResultToReference(attachment, uploadResult, referenceHelpers),
          );
        }

        return references;
      }

      function findLatestAssistant(messages) {
        for (let index = messages.length - 1; index >= 0; index -= 1) {
          if (messages[index]?.type === "assistant") {
            return messages[index];
          }
        }

        return null;
      }

      function collectAssistantText(assistant) {
        if (!assistant) {
          return "";
        }

        const parts = [];

        function visit(node) {
          if (!node) {
            return;
          }

          if (Array.isArray(node)) {
            for (const item of node) {
              visit(item);
            }
            return;
          }

          if (typeof node === "string") {
            parts.push(node);
            return;
          }

          if (typeof node !== "object") {
            return;
          }

          if (node.type === "assistant" && typeof node.content === "string") {
            parts.push(node.content);
          }

          if (Array.isArray(node.messages)) {
            visit(node.messages);
          }

          if (Array.isArray(node.content)) {
            visit(node.content);
          }
        }

        visit(assistant.messages || []);
        return parts.join("").trim();
      }

      function getAssistantTextParts(assistant) {
        if (!assistant) {
          return [];
        }

        const parts = [];

        function visit(node) {
          if (!node) {
            return;
          }

          if (Array.isArray(node)) {
            for (const item of node) {
              visit(item);
            }
            return;
          }

          if (typeof node === "string") {
            parts.push(node);
            return;
          }

          if (typeof node !== "object") {
            return;
          }

          if (node.type === "assistant" && typeof node.content === "string") {
            parts.push(node.content);
          }

          if (Array.isArray(node.messages)) {
            visit(node.messages);
          }

          if (Array.isArray(node.content)) {
            visit(node.content);
          }
        }

        visit(assistant.messages || []);
        return parts;
      }

      function assistantErrors(assistant) {
        if (!assistant || !Array.isArray(assistant.messages)) {
          return [];
        }

        return assistant.messages
          .filter((entry) => entry?.type === "error")
          .map((entry) => ({
            code: entry.code || null,
            message:
              entry.content ||
              entry.message ||
              `Error ${entry.code || ""}`.trim(),
          }))
          .filter((entry) => entry.message || entry.code);
      }

      function isBrowserGateDetail(detail) {
        return (
          /\[492\]/i.test(detail || "") ||
          /欢迎使用\s*Tabbit\s*浏览器/i.test(detail || "") ||
          /免费使用最全最先进的模型/i.test(detail || "")
        );
      }

      function assistantRequiresLogin(assistant) {
        return assistant?.messages?.some((entry) => entry?.type === "login") || false;
      }

      function summarizeStateMessages(messages, references) {
        return JSON.stringify({
          reference_count: references.length,
          messages: (messages || []).slice(-3).map((message) => ({
            type: message?.type || null,
            status: message?.status || null,
            generating: Boolean(message?.generating),
            content_type: typeof message?.content,
            content_preview:
              typeof message?.content === "string"
                ? message.content.slice(0, 160)
                : "",
            nested_types: Array.isArray(message?.messages)
              ? message.messages.slice(-5).map((entry) => ({
                  type: entry?.type || null,
                  status: entry?.status || null,
                  code: entry?.code || null,
                  content_type: typeof entry?.content,
                  content_preview:
                    typeof entry?.content === "string"
                      ? entry.content.slice(0, 160)
                      : "",
                }))
              : [],
          })),
        });
      }

      const runtime = captureWebpackRequire();
      const sendMessage = resolveSendMessage(runtime);
      const modes = resolveModes(runtime);

      const state = {
        messages: [],
      };
      let emittedText = "";

      let settled = false;
      let resolveDone;
      const done = new Promise((resolve) => {
        resolveDone = resolve;
      });

      const settle = (payload) => {
        if (settled) {
          return;
        }

        settled = true;
        clearTimeout(timer);
        resolveDone(payload);
      };

      let taskModeClicks = 0;
      const dismissTaskModePrompt = () => {
        if (taskModeClicks >= 2) {
          return false;
        }
        const latest = collectAssistantText(findLatestAssistant(state.messages));
        const bodyText = document.body?.innerText || "";
        if (!/是否启动任务模式/.test(latest) && !/是否启动任务模式/.test(bodyText)) {
          return false;
        }
        const candidates = Array.from(
          document.querySelectorAll(
            'button, [role="button"], [data-testid], [class*="option"], [class*="suggest"]',
          ),
        );
        const target = candidates.find((node) => {
          const label = (node.innerText || node.textContent || "").trim();
          return label === "直接回答" || label.startsWith("直接回答");
        });
        if (!target) {
          return false;
        }
        target.click();
        taskModeClicks += 1;
        return true;
      };

      const finishFromState = (source) => {
        if (dismissTaskModePrompt()) {
          return false;
        }
        const assistant = findLatestAssistant(state.messages);
        if (!assistant || assistant.generating) {
          emitDeltaFromAssistant(assistant);
          return false;
        }

        emitDeltaFromAssistant(assistant);

        if (assistantRequiresLogin(assistant)) {
          settle({
            ok: false,
            error: "login_required",
            detail: "The local Tabbit runtime profile is not logged in yet.",
            source,
          });
          return true;
        }

        const errors = assistantErrors(assistant);
        if (errors.length > 0) {
          const detail = errors
            .map((entry) =>
              entry.code ? `[${entry.code}] ${entry.message}` : entry.message,
            )
            .join("\n");
          if (isBrowserGateDetail(detail)) {
            settle({
              ok: false,
              error: "model_unavailable",
              detail,
              errorCodes: errors
                .map((entry) => entry.code)
                .filter(Boolean),
              partialText: collectAssistantText(assistant),
              source,
            });
            return true;
          }

          settle({
            ok: false,
            error: "tabbit_error",
            detail,
            errorCodes: errors
              .map((entry) => entry.code)
              .filter(Boolean),
            partialText: collectAssistantText(assistant),
            source,
          });
          return true;
        }

        const text = collectAssistantText(assistant);
        if (text) {
          settle({
            ok: true,
            text,
            source,
          });
          return true;
        }

        return false;
      };

      const emitDeltaFromAssistant = (assistant) => {
        if (!assistant || typeof self[streamBridgeName] !== "function") {
          return;
        }

        const nextText = getAssistantTextParts(assistant).join("").trim();
        if (!nextText || nextText.length <= emittedText.length) {
          return;
        }

        if (!nextText.startsWith(emittedText)) {
          emittedText = nextText;
          self[streamBridgeName]({ delta: nextText });
          return;
        }

        const delta = nextText.slice(emittedText.length);
        emittedText = nextText;
        if (delta) {
          self[streamBridgeName]({ delta });
        }
      };

      const setMessages = (_sessionId, updater) => {
        state.messages =
          typeof updater === "function" ? updater(state.messages) : updater;
        finishFromState("setMessages");
      };

      const timer = setTimeout(() => {
        const assistant = findLatestAssistant(state.messages);
        settle({
          ok: false,
          error: "timeout",
          detail: `Timed out after ${timeoutMs}ms waiting for Tabbit.`,
          partialText: collectAssistantText(assistant),
        });
      }, timeoutMs);

      let references = [];
      const delayFailure = (kind, detail) => {
        setTimeout(() => {
          if (!finishFromState(kind)) {
            settle({
              ok: false,
              error: kind,
              detail: `${detail}\nState: ${summarizeStateMessages(
                state.messages,
                references,
              )}`,
              partialText: collectAssistantText(findLatestAssistant(state.messages)),
            });
          }
        }, 100);
      };

      try {
        const uploadTimeoutMs = Math.min(
          Math.max(15_000, Math.floor(timeoutMs / 3)),
          60_000,
        );
        references = await uploadAttachments(runtime, attachments, uploadTimeoutMs);
      } catch (error) {
        settle({
          ok: false,
          error: "invalid_request",
          detail:
            error instanceof Error
              ? error.message
              : `Attachment upload failed: ${stringifyDetail(error)}`,
        });
        return done;
      }

      try {
        const maybePromise = sendMessage({
          messageId: null,
          message: prompt,
          originHTML: "",
          references,
          sessionId: "",
          model: selectedModel,
          selectedModels: [selectedModel],
          mod: modes.ASK,
          url: "",
          source: "singleSession",
          useDirectApi: false,
          models,
          updateSessionId: () => {},
          setMessages,
          setSessionTitle: () => {},
          shouldApplyAutoSessionTitle: () => true,
          onBeforeSend: () => {},
          startGenerating: () => {},
          stopGenerating: () => {
            delayFailure(
              "stopGenerating_without_text",
              "Tabbit stopped without returning text.",
            );
          },
          associateTabWithSession: () => {},
          updateBrowserUseStatus: () => {},
          errorMessages: {},
          onModelChange: () => {},
          refreshModels: () => {},
          onChatFinish: () => {
            delayFailure(
              "chatFinished_without_text",
              "Tabbit finished without returning text.",
            );
          },
          onFailed: (...args) => {
            delayFailure(
              "send_failed",
              summarizeFailure(args) || "Tabbit send failed.",
            );
          },
        });

        Promise.resolve(maybePromise).catch((error) => {
          settle({
            ok: false,
            error: "send_threw",
            detail: stringifyDetail(error),
          });
        });
      } catch (error) {
        settle({
          ok: false,
          error: "send_threw",
          detail: stringifyDetail(error),
        });
      }

        return done;
      },
      {
        prompt,
        selectedModel,
        timeoutMs,
        models,
        streamBridgeName: streamId,
        uploadBridgeName,
        attachments,
      },
    );
  } catch (error) {
    return {
      ok: false,
      error: "send_threw",
      detail: serializeError(error),
    };
  }
}

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function escapeHtmlText(value) {
  return String(value)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

function parseSseBlock(block) {
  let eventName = "message";
  const dataLines = [];
  for (const line of block.split("\n")) {
    if (line.startsWith("event:")) {
      eventName = line.slice(6).trim() || eventName;
    } else if (line.startsWith("data:")) {
      dataLines.push(line.slice(5).trimStart());
    }
  }

  if (!dataLines.length) {
    return null;
  }

  const raw = dataLines.join("\n");
  let data = null;
  try {
    data = JSON.parse(raw);
  } catch {
    data = null;
  }
  return { event: eventName, data, raw };
}

function withAttemptId(id, reason, attempt) {
  const base = cleanText(id) || `tab_${crypto.randomUUID()}`;
  return `${base.slice(0, 40)}_${reason}${attempt}_${crypto.randomBytes(4).toString("hex")}`;
}

function directHttpFailure(status, bodyText, options = {}) {
  const detail = cleanText(bodyText).slice(0, 300);
  const promptChars = Number(options.promptChars || 0);

  if (
    status === 409 &&
    /client_run_id|client_message_id/i.test(detail) &&
    /already belongs to room/i.test(detail)
  ) {
    return {
      ok: false,
      error: "run_id_conflict",
      detail: `Tabbit rejected a reused run id: ${detail}`,
      source: "direct_api",
    };
  }

  if (status === 401 || status === 403) {
    return {
      ok: false,
      error: "login_required",
      detail: `Tabbit API returned HTTP ${status}. Run \`tabbit2api-rust login --refresh\` and sign in again.`,
      source: "direct_api",
    };
  }

  if (status === 429) {
    if (/操作过于频繁|rate[\s-]?limit|too many requests|frequent/i.test(detail)) {
      return {
        ok: false,
        error: "rate_limited",
        detail: `Tabbit API returned HTTP 429: ${detail}`,
        source: "direct_api",
        retryAfterMs: retryAfterMsForRateLimit(),
      };
    }

    if (
      /欢迎使用\s*Tabbit\s*浏览器|sign[\s-]?in|login/i.test(detail) &&
      promptChars > LARGE_AGENT_PROMPT_CHARS
    ) {
      return {
        ok: false,
        error: "prompt_too_large",
        detail: `Tabbit rejected a ${promptChars}-character prompt. Reduce the current user input, attachment metadata, tool schema, or recent context.`,
        source: "direct_api",
      };
    }

    if (/欢迎使用\s*Tabbit\s*浏览器|sign[\s-]?in|login/i.test(detail)) {
      return {
        ok: false,
        error: "login_required",
        detail:
          "Tabbit returned the sign-in gate. Run `tabbit2api-rust login --refresh` and sign in again.",
        source: "direct_api",
      };
    }

    return {
      ok: false,
      error: "rate_limited",
      detail: `Tabbit API returned HTTP 429: ${detail}`,
      source: "direct_api",
      retryAfterMs: retryAfterMsForRateLimit(),
    };
  }

  if (status >= 500) {
    return {
      ok: false,
      error: "upstream_error",
      detail: `Tabbit API returned HTTP ${status}: ${detail}`,
      source: "direct_api",
    };
  }

  if (/not allowed|not present|model/i.test(detail) && isTabbitModelUnavailableText(detail)) {
    return {
      ok: false,
      error: "model_unavailable",
      detail: `Tabbit API returned HTTP ${status}: ${detail}`,
      source: "direct_api",
    };
  }

  return {
    ok: false,
    error: "direct_api_unavailable",
    detail: `Tabbit API returned HTTP ${status}: ${detail}`,
    source: "direct_api",
  };
}

let cachedCookieHeader = "";
let cachedCookieAt = 0;
const COOKIE_TTL_MS = Number(process.env.TABBIT_COOKIE_TTL_MS || 10 * 60_000);
const DIRECT_USER_AGENT =
  process.env.TABBIT_USER_AGENT ||
  "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/141.0.0.0 Safari/537.36";

async function getDirectCookieHeader(bridge, { force = false } = {}) {
  if (
    !force &&
    cachedCookieHeader &&
    Date.now() - cachedCookieAt < COOKIE_TTL_MS
  ) {
    return cachedCookieHeader;
  }

  const cookies = await bridge.context.cookies(TABBIT_WEB_ORIGIN);
  cachedCookieHeader = cookies
    .filter((cookie) => cookie.value)
    .map((cookie) => `${cookie.name}=${cookie.value}`)
    .join("; ");
  cachedCookieAt = Date.now();
  return cachedCookieHeader;
}

function finiteNumber(value) {
  if (typeof value === "number" && Number.isFinite(value)) {
    return value;
  }
  if (typeof value === "string" && value.trim()) {
    const parsed = Number(value.trim().replace(/%$/, ""));
    return Number.isFinite(parsed) ? parsed : null;
  }
  return null;
}

function textOrNull(value) {
  return typeof value === "string" && value.trim() ? value.trim() : null;
}

function booleanOrNull(value) {
  return typeof value === "boolean" ? value : null;
}

/**
 * Turns Tabbit's subscription commerce payload into a small, stable surface.
 * It intentionally drops account identifiers and does not reinterpret the
 * percentage as tokens, money, or a model-specific multiplier.
 */
export function normalizeTabbitQuota(payload, fetchedAt = new Date()) {
  if (!payload || typeof payload !== "object" || Array.isArray(payload)) {
    throw new Error("Tabbit quota response was not a JSON object.");
  }

  const plans = Array.isArray(payload.membership_plan_details)
    ? payload.membership_plan_details
    : [];
  const activePlan =
    plans.find((plan) => plan?.status === "active") || plans[0] || null;

  return {
    provider: "tabbit",
    quota_kind: "subscription_usage",
    plan:
      textOrNull(activePlan?.plan_display_name) ||
      textOrNull(payload.member_level),
    plan_level:
      textOrNull(activePlan?.plan_level) || textOrNull(payload.member_level),
    plan_status: textOrNull(activePlan?.status),
    usage_percentage: finiteNumber(payload.usage_percentage),
    remaining_reset_hours: finiteNumber(payload.remaining_reset_hours),
    remaining_reset_minutes: finiteNumber(payload.remaining_reset_minutes),
    current_cycle_start: textOrNull(payload.current_cycle_start),
    current_cycle_end: textOrNull(payload.current_cycle_end),
    membership_end_time: textOrNull(payload.membership_end_time),
    membership_entitlement_end_time: textOrNull(
      payload.membership_entitlement_end_time,
    ),
    is_subscription: booleanOrNull(payload.is_subscription),
    is_cancel_subscription: booleanOrNull(payload.is_cancel_subscription),
    unused_reset_coupon_count: finiteNumber(payload.unused_reset_coupon_count),
    source: "tabbit_web_commerce",
    official: false,
    fetched_at: new Date(fetchedAt).toISOString(),
  };
}

export async function getTabbitQuota({ force = false } = {}) {
  if (
    !force &&
    quotaCache &&
    quotaCache.expiresAt > Date.now()
  ) {
    return quotaCache.value;
  }

  const bridge = await ensureBridge();
  const url = `${TABBIT_WEB_ORIGIN}/api/commerce/quota/v1/usage`;
  let answer;
  try {
    const page = await ensureChatPage(bridge);
    await ensureLiveSessionCookies(bridge, page);
    answer = await evaluateTabbitPageWithNavigationRetry(
      page,
      async (target) => {
        const response = await fetch(target, {
          credentials: "include",
          headers: { accept: "application/json" },
          signal: AbortSignal.timeout(20_000),
        });
        const text = await response.text();
        let body = null;
        try {
          body = text ? JSON.parse(text) : null;
        } catch {
          // The caller reports a stable error without echoing response content.
        }
        return { ok: response.ok, status: response.status, body };
      },
      url,
    );
  } catch (error) {
    rememberBridgeError(error, "getTabbitQuota");
    throw new Error(
      `Tabbit quota request failed: ${serializeError(error)}`,
    );
  }

  if (!answer.ok) {
    const error = new Error(`Tabbit quota request failed: HTTP ${answer.status}`);
    rememberBridgeError(error, "getTabbitQuota");
    throw error;
  }

  if (!answer.body) {
    const wrapped = new Error("Tabbit quota response was not valid JSON.");
    rememberBridgeError(wrapped, "getTabbitQuota");
    throw wrapped;
  }
  const value = normalizeTabbitQuota(answer.body);
  quotaCache = {
    expiresAt: Date.now() + QUOTA_CACHE_MS,
    value,
  };
  return value;
}

function directHeaders(cookieHeader, accept = "application/json") {
  return {
    cookie: cookieHeader,
    accept,
    "content-type": "application/json",
    origin: TABBIT_WEB_ORIGIN,
    referer: `${TABBIT_WEB_ORIGIN}/`,
    "user-agent": DIRECT_USER_AGENT,
  };
}

async function deleteDirectRoomHttp(cookieHeader, roomId) {
  if (!roomId || !cookieHeader) {
    return;
  }
  try {
    await fetch(`${TABBIT_WEB_ORIGIN}/api/v0/chat/sessions/${roomId}`, {
      method: "DELETE",
      headers: directHeaders(cookieHeader),
    });
  } catch {
    // Session cleanup is best-effort.
  }
}

async function runDirectRequest(cookieHeader, options) {
  const origin = TABBIT_WEB_ORIGIN;
  const { prompt, selectedModel, onDelta, effort, signal, keepRoom, clientMessageId } = options;
  let roomId = cleanText(options.roomId);
  const reusedRoom = Boolean(roomId);

  if (!roomId) {
    const createResponse = await fetch(`${origin}/api/v3/chat/rooms`, {
      method: "POST",
      headers: directHeaders(cookieHeader),
      body: "{}",
      signal,
    });
    if (!createResponse.ok) {
      return directHttpFailure(
        createResponse.status,
        await createResponse.text().catch(() => ""),
        { promptChars: prompt.length },
      );
    }

    const room = await createResponse.json().catch(() => null);
    roomId = cleanText(room?.room_id || room?.chat_session_id);
    if (!roomId) {
      return {
        ok: false,
        error: "direct_api_unavailable",
        detail: "Tabbit did not return a room id.",
        source: "direct_api",
      };
    }
  }

  const cleanupRoom = () => {
    if (!reusedRoom && !keepRoom) {
      void deleteDirectRoomHttp(cookieHeader, roomId);
    }
  };

  const joinResponse = await fetch(
    `${origin}/api/v3/chat/rooms/${roomId}/join`,
    {
      method: "POST",
      headers: directHeaders(cookieHeader, "text/event-stream"),
      body: JSON.stringify({
        page_instance_id: crypto.randomUUID(),
        device_id_hash: DEVICE_ID_HASH,
        surface: "session",
        supports_run_retry: true,
        last_event_id: null,
      }),
      signal,
    },
  );
  if (!joinResponse.ok) {
    cleanupRoom();
    return {
      ...directHttpFailure(
        joinResponse.status,
        await joinResponse.text().catch(() => ""),
        { promptChars: prompt.length },
      ),
      roomId,
    };
  }

  await sleep(300);

  const clientId = cleanText(clientMessageId) || `tab_${crypto.randomUUID()}`;
  const thinking =
    normalizeThinkingEffort(effort) ||
    normalizeThinkingEffort(process.env.TABBIT_DEFAULT_THINKING || "");

  const runResponse = await fetch(`${origin}/api/v3/chat/rooms/${roomId}/runs`, {
    method: "POST",
    headers: directHeaders(cookieHeader),
    signal,
    body: JSON.stringify({
      client_run_id: clientId,
      client_message_id: clientId,
      agent_plan_mode_enabled: DIRECT_AGENT_PLAN,
      input_payload: {
        task_name: "chat",
        content: prompt,
        parent_message_id: null,
        selected_model: [selectedModel],
        references: [],
        metadatas: {
          html_content: `<p>${escapeHtmlText(prompt).replace(/\n/g, "<br/>")}</p>`,
        },
        page_info_list: [],
        is_mobile: false,
        agent_mode: false,
        ...(thinking ? { thinking } : {}),
      },
    }),
  });
  if (!runResponse.ok) {
    cleanupRoom();
    return {
      ...directHttpFailure(
        runResponse.status,
        await runResponse.text().catch(() => ""),
        { promptChars: prompt.length },
      ),
      roomId,
    };
  }
  await runResponse.text().catch(() => "");

  const reader = joinResponse.body?.getReader();
  if (!reader) {
    cleanupRoom();
    return {
      ok: false,
      error: "direct_api_unavailable",
      detail: "Tabbit SSE stream is unavailable.",
      source: "direct_api",
      roomId,
    };
  }

  const decoder = new TextDecoder();
  let buffer = "";
  let text = "";
  let failure = null;
  let stop = false;
  const startedAt = Date.now();
  const eventCounts = new Map();
  let sawCompleted = false;
  let delivered = false;

  const handleBlock = (block) => {
    const entry = parseSseBlock(block);
    if (!entry) {
      return false;
    }

    eventCounts.set(
      entry.event,
      (eventCounts.get(entry.event) || 0) + 1,
    );
    const payload = entry.data?.payload || {};
    if (entry.event === "assistant_message_delta") {
      const delta =
        typeof payload.delta === "string"
          ? payload.delta
          : typeof payload.chunk_payload?.content === "string"
            ? payload.chunk_payload.content
            : "";
      if (delta) {
        text += delta;
        if (typeof onDelta === "function") {
          delivered = true;
          onDelta(delta);
        }
      }
      return false;
    }

    if (
      entry.event === "run_failed" ||
      entry.event === "run_error" ||
      entry.event === "error"
    ) {
      failure =
        payload.error ||
        payload.message ||
        payload.detail ||
        entry.raw ||
        entry.event;
      return true;
    }

    if (entry.event === "run_completed") {
      sawCompleted = true;
      if (payload.status && payload.status !== "COMPLETED") {
        failure = `Run status ${payload.status}`;
      }
      return true;
    }

    return false;
  };

  try {
    while (!stop) {
      const { done, value } = await reader.read();
      if (done) {
        break;
      }
      buffer = `${buffer}${decoder.decode(value, { stream: true })}`.replace(
        /\r\n/g,
        "\n",
      );

      let index = buffer.indexOf("\n\n");
      while (!stop && index >= 0) {
        const block = buffer.slice(0, index);
        buffer = buffer.slice(index + 2);
        if (block.trim()) {
          stop = handleBlock(block);
        }
        index = buffer.indexOf("\n\n");
      }
    }
    if (!stop && buffer.trim()) {
      stop = handleBlock(buffer);
      buffer = "";
    }
  } finally {
    await reader.cancel().catch(() => {});
    cleanupRoom();
  }

  if (failure) {
    const detail =
      typeof failure === "string" ? failure : JSON.stringify(failure);
    if (isTabbitModelUnavailableText(detail) || /\[492\]/i.test(detail)) {
      return {
        ok: false,
        error: "model_unavailable",
        detail,
        source: "direct_api",
        roomId,
      };
    }
    if (/login|sign[\s-]?in|unauthori[sz]ed/i.test(detail)) {
      return {
        ok: false,
        error: "login_required",
        detail,
        source: "direct_api",
        roomId,
      };
    }
    return {
      ok: false,
      error: "tabbit_error",
      detail,
      source: "direct_api",
      roomId,
    };
  }

  const eventSummary =
    [...eventCounts.entries()].map(([name, count]) => `${name}:${count}`).join(",") ||
    "none";
  const streamDiagnostics = `events=${eventSummary} completed=${sawCompleted} textChars=${text.length} durationMs=${Date.now() - startedAt}`;

  if (!text.trim()) {
    return {
      ok: false,
      error: sawCompleted ? "chatFinished_without_text" : "stream_incomplete",
      detail: `Tabbit ${sawCompleted ? "finished" : "closed the stream"} without returning visible text (${streamDiagnostics}).`,
      source: "direct_api",
      roomId,
      retryable: true,
    };
  }

  if (!sawCompleted) {
    // A stream that closes before run_completed has already streamed whatever it produced.
    // Retrying would duplicate it, so report the truncation instead of guessing completion.
    return {
      ok: false,
      error: "stream_incomplete",
      detail: `Tabbit closed the stream before run_completed (${streamDiagnostics}).`,
      source: "direct_api",
      roomId,
      partialText: text.trim(),
      partialStreamed: delivered,
      retryable: !delivered,
    };
  }

  return { ok: true, text: text.trim(), source: "direct_api", roomId };
}

async function sendUsingDirectApi(
  bridge,
  {
    prompt,
    selectedModel,
    timeoutMs,
    onDelta,
    effort,
    roomId,
    keepRoom,
    signal,
    clientMessageId,
  },
) {
  const controller = new AbortController();
  let timedOut = false;
  const timer = setTimeout(() => {
    timedOut = true;
    controller.abort();
  }, timeoutMs);
  if (signal) {
    if (signal.aborted) {
      controller.abort();
    } else {
      signal.addEventListener("abort", () => controller.abort(), {
        once: true,
      });
    }
  }
  const isCancelled = () => Boolean(signal?.aborted);

  try {
    let activeRoomId = roomId;
    let cookieRefreshed = false;
    let rateLimitRetries = 0;
    let emptyRetries = 0;
    let runIdConflicts = 0;
    let runMessageId = cleanText(clientMessageId) || `tab_${crypto.randomUUID()}`;

    while (true) {
      if (isCancelled()) {
        return cancelledResult(activeRoomId);
      }

      const cookieHeader = await getDirectCookieHeader(bridge, {
        force: cookieRefreshed,
      });
      if (!cookieHeader) {
        return {
          ok: false,
          error: "login_required",
          detail:
            "The runtime profile has no Tabbit auth cookie. Run `tabbit2api-rust login --refresh` and sign in again.",
          source: "direct_api",
          roomId: activeRoomId,
        };
      }

      const paced = await paceDirectRun(controller.signal);
      if (!paced) {
        return cancelledResult(activeRoomId);
      }

      bridgeStats.runs += 1;
      const result = await Promise.race([
        runDirectRequest(cookieHeader, {
          prompt,
          selectedModel,
          onDelta,
          effort,
          roomId: activeRoomId,
          keepRoom,
          clientMessageId: runMessageId,
          signal: controller.signal,
        }),
        new Promise((_resolve, reject) => {
          controller.signal.addEventListener("abort", () => {
            reject(new Error(`Timed out after ${timeoutMs}ms waiting for Tabbit.`));
          });
        }),
      ]).catch((error) => ({
        ok: false,
        error: isCancelled()
          ? "cancelled"
          : timedOut
            ? "timeout"
            : "direct_api_unavailable",
        detail: isCancelled()
          ? "Request cancelled by the client."
          : serializeError(error),
        source: "direct_api",
        roomId: activeRoomId,
      }));

      if (keepRoom || roomId) {
        if (result.roomId) {
          activeRoomId = result.roomId;
        }
      } else {
        activeRoomId = undefined;
      }

      if (isCancelled()) {
        bridgeStats.cancelled += 1;
        return cancelledResult(activeRoomId);
      }

      if (result.error === "login_required" && !cookieRefreshed) {
        bridgeStats.authFailures += 1;
        cookieRefreshed = true;
        // The forced header refresh below only re-reads the same rejected cookies from the
        // context; re-sync the live browser's cookies first so the retry can actually succeed.
        await ensureLiveSessionCookies(bridge, bridge.page, { force: true });
        continue;
      }

      if (result.error === "run_id_conflict") {
        bridgeStats.retried += 1;
        if (runIdConflicts < RUN_ID_CONFLICT_RETRIES) {
          runIdConflicts += 1;
          runMessageId = withAttemptId(clientMessageId, "id", runIdConflicts);
          console.warn(
            `[tabbit-direct] run id conflict, retry ${runIdConflicts}/${RUN_ID_CONFLICT_RETRIES} with a fresh id`,
          );
          continue;
        }
      }

      if (result.retryable && emptyRetries < EMPTY_RESPONSE_RETRIES) {
        bridgeStats.retried += 1;
        emptyRetries += 1;
        runMessageId = withAttemptId(clientMessageId, "empty", emptyRetries);
        // Keep the room: with room reuse the prompt may contain only the new messages, so a
        // fresh room would silently lose the earlier turns. A retry with the same history is
        // safer than a context-free answer.
        console.warn(
          `[tabbit-direct] empty response (${result.error}), retry ${emptyRetries}/${EMPTY_RESPONSE_RETRIES}${activeRoomId ? ` room=${activeRoomId.slice(0, 8)}` : ""}: ${cleanText(result.detail).slice(0, 180)}`,
        );
        continue;
      }

      if (isRateLimitFailure(result)) {
        bridgeStats.rateLimited += 1;
        noteRateLimit(result.detail);
        if (rateLimitRetries < RATE_LIMIT_MAX_RETRIES) {
          bridgeStats.retried += 1;
          console.warn(
            `[tabbit-rate-limit] retry ${rateLimitRetries + 1}/${RATE_LIMIT_MAX_RETRIES}: ${cleanText(result.detail).slice(0, 120)}`,
          );
          rateLimitRetries += 1;
          continue;
        }
      }

      if (result.ok) {
        bridgeStats.ok += 1;
        noteDirectSuccess();
      } else {
        bridgeStats.failed += 1;
        if (result.error === "login_required") {
          bridgeStats.authFailures += 1;
        }
      }

      return result;
    }
  } finally {
    clearTimeout(timer);
  }
}

export async function getTabbitModels() {
  if (modelCache && modelCache.expiresAt > Date.now()) {
    return modelCache.models;
  }

  const bridge = await ensureBridge();
  let payload;
  try {
    if (DIRECT_API_ENABLED) {
      try {
        const response = await bridge.context.request.get(TABBIT_MODELS_URL, {
          headers: { accept: "application/json" },
          timeout: 30_000,
        });
        if (!response.ok()) {
          throw new Error(
            `Tabbit model list request failed: ${response.status()}`,
          );
        }
        payload = await response.json();
      } catch {
        // Fall back to the page fetch below.
      }
    }

    if (!payload) {
      const page = await ensureChatPage(bridge);
      payload = await evaluateTabbitPageWithNavigationRetry(page, async (url) => {
        const response = await fetch(url, {
          credentials: "include",
          headers: {
            accept: "application/json",
          },
        });

        if (!response.ok) {
          throw new Error(`Tabbit model list request failed: ${response.status}`);
        }

        return response.json();
      }, TABBIT_MODELS_URL);
    }
  } catch (error) {
    rememberBridgeError(error, "getTabbitModels");
    throw error;
  }

  const models = Array.isArray(payload?.models) ? payload.models : [];

  modelCache = {
    expiresAt: Date.now() + MODEL_CACHE_MS,
    models,
  };

  return models;
}

export async function getGatewayModelCatalog() {
  const models = await getTabbitModels();
  return filterAllowedGatewayModels(buildGatewayCatalogBundle(models).models);
}

export async function getBridgeHealth() {
  if (!bridgePromise) {
    return {
      status: "ok",
      mode: "tabbit-web-bridge",
      runtimeInitialized: false,
      ...bridgeDiagnostics(),
    };
  }

  try {
    const bridge = await bridgePromise;
    const page =
      bridge.page && !bridge.page.isClosed()
        ? bridge.page
        : bridge.context.pages().find((candidate) => !candidate.isClosed()) ||
          null;

    if (!page) {
      return {
        status: "ok",
        mode: "tabbit-web-bridge",
        runtimeInitialized: true,
        pageReady: false,
        ...bridgeDiagnostics(bridge.profile),
      };
    }

    return {
      status: "ok",
      mode: "tabbit-web-bridge",
      runtimeInitialized: true,
      pageReady: true,
      ...bridgeDiagnostics(bridge.profile),
      ...(await readLoginState(page)),
    };
  } catch (error) {
    rememberBridgeError(error, "getBridgeHealth");
    return {
      status: "degraded",
      mode: "tabbit-web-bridge",
      runtimeInitialized: true,
      ...bridgeDiagnostics(),
      error: serializeError(error),
    };
  }
}

export async function sendPromptToTabbit({
  prompt,
  model,
  timeoutMs = DEFAULT_TIMEOUT_MS,
  onDelta,
  attachments = [],
  effort = "",
  roomId,
  keepRoom = false,
  signal,
  clientMessageId,
}) {
  return runExclusively(async () => {
    if (signal?.aborted) {
      return cancelledResult(roomId);
    }

    const requestedModelAlias = normalizeRequestedModelId(model);
    let bridge;
    try {
      bridge = await ensureBridge();
    } catch (error) {
      rememberBridgeError(error, "sendPromptToTabbit.ensureBridge");
      throw error;
    }

    let rawModels = [];
    let catalogBundle = buildGatewayCatalogBundle(rawModels);

    try {
      rawModels = await getTabbitModels();
      catalogBundle = buildGatewayCatalogBundle(rawModels);
    } catch {
      rawModels = [];
      catalogBundle = buildGatewayCatalogBundle(rawModels);
    }

    const routePlan = resolveRoutePlan(model, catalogBundle);
    if (!routePlan.ok) {
      return routePlan.result;
    }

    const routeAttempts = buildRouteAttempts(routePlan, catalogBundle);
    const allowChain =
      routePlan.kind === "priority_chain" ||
      (ROUTE_FALLBACK && routePlan.kind === "direct");
    let materializedAttachments;
    try {
      materializedAttachments = await materializeAttachmentsForUpload(attachments);
    } catch (error) {
      return {
        ok: false,
        error: "invalid_request",
        detail: error instanceof Error ? error.message : String(error),
        requestedModelAlias: routePlan.requestedModelAlias,
        attemptedModels: [],
        fallbackHappened: false,
      };
    }

    const attemptedModels = [];

    for (let index = 0; index < routeAttempts.length; index += 1) {
      const attempt = routeAttempts[index];
      attemptedModels.push(attempt.gatewayModelId);

      let result;
      if (
        catalogBundle.catalogAvailable &&
        attempt.availableInTabbitCatalog === false
      ) {
        result = {
          ok: false,
          error: "model_unavailable",
          detail: `${attempt.gatewayModelId} is not present in the current Tabbit model catalog.`,
        };
      } else {
        const sendOptions = {
          prompt,
          selectedModel: attempt.selectedModel,
          timeoutMs,
          models: rawModels,
          onDelta,
          attachments: materializedAttachments,
          effort,
        };
        const hasAttachments = materializedAttachments.length > 0;
        const requiresUiThinking = Boolean(
          normalizeThinkingEffort(effort) ||
            normalizeThinkingEffort(process.env.TABBIT_DEFAULT_THINKING || ""),
        );
        const directEligible =
          DIRECT_API_ENABLED &&
          Date.now() >= directApiDisabledUntil &&
          !hasAttachments;

        if (!directEligible) {
          console.log(
            `[tabbit-direct] skipped: enabled=${DIRECT_API_ENABLED} cooldown_ms=${Math.max(0, directApiDisabledUntil - Date.now())} attachments=${materializedAttachments.length}`,
          );
        }
        if (directEligible) {
          const directOptions = {
            prompt,
            selectedModel: attempt.selectedModel,
            timeoutMs,
            onDelta,
            effort,
            roomId,
            keepRoom,
            signal,
            clientMessageId:
              index === 0 || !clientMessageId
                ? clientMessageId
                : `${String(clientMessageId).slice(0, 40)}_r${index}_${crypto.randomBytes(4).toString("hex")}`,
          };
          result = await sendUsingDirectApi(bridge, directOptions);
          if (!result.ok && result.error === "cancelled") {
            return result;
          }
          if (!result.ok && result.error === "direct_api_unavailable") {
            await sleep(1200);
            result = await sendUsingDirectApi(bridge, directOptions);
          }
          if (!result.ok && result.error === "cancelled") {
            return result;
          }
          if (!result.ok && result.error === "direct_api_unavailable") {
            directApiDisabledUntil = Date.now() + DIRECT_RETRY_COOLDOWN_MS;
            console.warn(
              `[tabbit-direct] cooling down ${Math.round(DIRECT_RETRY_COOLDOWN_MS / 1000)}s after failure: ${cleanText(result.detail).slice(0, 160)}`,
            );
            const uiAllowed =
              hasAttachments || requiresUiThinking || UI_FALLBACK_ENABLED;
            result = uiAllowed
              ? null
              : { ...result, failure_reason: "upstream_unavailable" };
          }
          if (
            result &&
            !result.ok &&
            (result.error === "chatFinished_without_text" ||
              result.error === "stream_incomplete" ||
              result.error === "run_id_conflict") &&
            !result.partialStreamed
          ) {
            // The direct channel accepted the run but produced no usable answer. Its id and
            // room are still usable for later turns; only this attempt moves to the page.
            const uiAllowed =
              hasAttachments || requiresUiThinking || UI_FALLBACK_ENABLED;
            console.warn(
              `[tabbit-direct] no usable text (${result.error}); ${uiAllowed ? "falling back to the Tabbit page" : "returning the error"}`,
            );
            if (uiAllowed) {
              result = null;
            }
          }
        }

        if (!result && signal?.aborted) {
          result = cancelledResult(roomId);
        }

        if (!result) {
          const page = await ensureChatPage(bridge);
          const loginState = await readLoginState(page);
          const loginFailure = diagnoseLoginState(
            loginState,
            routePlan.requestedModelAlias,
            prompt,
          );
          if (loginFailure) {
            result = loginFailure;
          } else if (hasAttachments && !pageModuleSendUnavailable) {
            // The UI fallback cannot inject attachments; use the page module
            // upload path even when UI thinking was requested.
            result = await sendUiWithRecovery(
              page,
              sendUsingPageModule,
              sendOptions,
            );
            if (shouldFallbackToTabbitUi(result)) {
              pageModuleSendUnavailable = true;
              result = await sendUiWithRecovery(
                page,
                sendUsingPageUi,
                sendOptions,
              );
            }
          } else if (requiresUiThinking || pageModuleSendUnavailable) {
            result = await sendUiWithRecovery(
              page,
              sendUsingPageUi,
              sendOptions,
            );
          } else {
            result = await sendUiWithRecovery(
              page,
              sendUsingPageModule,
              sendOptions,
            );
            if (shouldFallbackToTabbitUi(result)) {
              pageModuleSendUnavailable = true;
              result = await sendUiWithRecovery(
                page,
                sendUsingPageUi,
                sendOptions,
              );
            }
          }
        }
      }

      const decoratedResult = {
        ...result,
        detail: result.ok
          ? result.detail
          : appendPromptDiagnostics(result.detail, prompt),
        selectedModel: attempt.selectedModel,
        gatewayModelId: attempt.gatewayModelId,
        requestedModelAlias: routePlan.requestedModelAlias,
        ...(routePlan.remappedFrom ? { remappedFrom: routePlan.remappedFrom } : {}),
        attemptedModels: [...attemptedModels],
        fallbackHappened: index > 0,
      };

      if (decoratedResult.ok) {
        return decoratedResult;
      }

      const failure = classifyAttemptFailure(decoratedResult);
      if (
        !allowChain ||
        !failure.retryable ||
        index === routeAttempts.length - 1
      ) {
        return {
          ...sanitizeUiFailure(decoratedResult),
          failure_reason: failure.reason,
        };
      }
    }

    return {
      ok: false,
      error: "tabbit_error",
      detail: "No Tabbit route attempts were executed.",
      requestedModelAlias: routePlan.requestedModelAlias,
      attemptedModels,
      fallbackHappened: attemptedModels.length > 1,
    };
  });
}

export async function deleteGatewayRoom(roomId) {
  const id = cleanText(roomId);
  if (!id || !bridgePromise) {
    return false;
  }

  try {
    const bridge = await bridgePromise;
    const cookieHeader = await getDirectCookieHeader(bridge);
    if (!cookieHeader) {
      return false;
    }
    await deleteDirectRoomHttp(cookieHeader, id);
    return true;
  } catch {
    return false;
  }
}
