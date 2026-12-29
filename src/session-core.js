// >>> rust-anything: session-core-rs is on. `rust-anything disable ../rust/session-core-rs` removes this block.
// @ts-ignore
const __rustAnything_session_core_rs = ((p) => p && p.env.RUST_ANYTHING_MODE !== 'old' && p.env.RUST_ANYTHING_UNIT_SESSION_CORE !== 'original' && (() => { try { const m = p.getBuiltinModule('node:module'); const at = p.getBuiltinModule('node:path').join(import.meta.dirname, "../rust/session-core-rs/index.cjs"); return m.createRequire(at)(at) } catch (e) { if (p.env.RUST_ANYTHING_MODE === 'new') throw e } })())(globalThis.process)
// @ts-ignore
if (__rustAnything_session_core_rs) { contentBlocksToText = __rustAnything_session_core_rs.contentBlocksToText; resolveThinkingEffort = __rustAnything_session_core_rs.resolveThinkingEffort; parseStructuredEnvelope = __rustAnything_session_core_rs.parseStructuredEnvelope }
// <<< rust-anything: session-core-rs
import crypto from "node:crypto";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { countTokens } from "@anthropic-ai/tokenizer";
import {
  collectAnthropicAttachments,
  collectOpenAiAttachments,
  isAnthropicAttachmentBlock,
  isOpenAiAttachmentPart,
  summarizeAttachmentsForPrompt,
} from "./attachments.js";

function randomId(prefix) {
  return `${prefix}_${crypto.randomUUID().replaceAll("-", "")}`;
}

function cleanText(value) {
  return typeof value === "string" ? value.trim() : "";
}

function repairTextEncoding(value) {
  const text = typeof value === "string" ? value : "";
  if (!text) {
    return "";
  }

  try {
    const scoreMojibake = (candidate) => {
      let score = 0;
      for (const char of candidate) {
        const code = char.charCodeAt(0);
        if (code >= 0x80 && code <= 0x9f) {
          score += 4;
        }
      }
      for (const span of candidate.match(/[\u00a0-\u00ff]{2,}/g) || []) {
        score += span.length;
      }
      return score;
    };

    const originalScore = scoreMojibake(text);
    if (originalScore === 0) {
      return text;
    }

    const decoded = Buffer.from(text, "latin1").toString("utf8");
    const decodedScore = scoreMojibake(decoded);
    const replacementCount = (decoded.match(/\uFFFD/g) || []).length;
    return decoded &&
      decodedScore < originalScore &&
      replacementCount <= Math.max(2, Math.floor(originalScore / 8))
      ? decoded
      : text;
  } catch {
    return text;
  }
}

function clone(value) {
  return value == null ? value : JSON.parse(JSON.stringify(value));
}

function promptJson(value) {
  return JSON.stringify(value);
}

const LEAN_PROMPT = process.env.TABBIT_LEAN_PROMPT === "1";

export const TABBIT_PROMPT_TARGET_CHARS = Number(
  process.env.TABBIT_PROMPT_TARGET_CHARS || (LEAN_PROMPT ? 12_000 : 19_000),
);
export const TABBIT_PROMPT_MAX_CHARS = Number(
  process.env.TABBIT_PROMPT_MAX_CHARS || (LEAN_PROMPT ? 14_000 : 20_500),
);
// Attachment turns run on the slow UI channel; a long prompt pushes generation past the
// client's retry patience, so they get a smaller budget.
export const TABBIT_ATTACHMENT_PROMPT_TARGET_CHARS = Number(
  process.env.TABBIT_ATTACHMENT_PROMPT_TARGET_CHARS || 6_000,
);
export const TABBIT_ATTACHMENT_PROMPT_MAX_CHARS = Number(
  process.env.TABBIT_ATTACHMENT_PROMPT_MAX_CHARS || 8_000,
);

const PROMPT_CONTEXT_SECTION_CHARS = Number(
  process.env.TABBIT_CONTEXT_SECTION_CHARS || (LEAN_PROMPT ? 4_000 : 8_000),
);
const PROMPT_RECENT_MESSAGE_COUNT = Number(
  process.env.TABBIT_RECENT_MESSAGE_COUNT || (LEAN_PROMPT ? 4 : 6),
);
const TOOL_RESULT_MAX_CHARS = Number(
  process.env.TABBIT_TOOL_RESULT_CHARS || (LEAN_PROMPT ? 2_000 : 0),
);
const TOOL_DESCRIPTION_MAX_CHARS = Number(
  process.env.TABBIT_TOOL_DESCRIPTION_CHARS || (LEAN_PROMPT ? 200 : 0),
);
const TOOL_SCHEMA_DESCRIPTION_MAX_CHARS = Number(
  process.env.TABBIT_TOOL_SCHEMA_DESCRIPTION_CHARS || (LEAN_PROMPT ? 80 : 0),
);

const ROOM_REUSE_ENABLED =
  String(process.env.TABBIT_ROOM_REUSE ?? "1").toLowerCase() !== "0";
const ROOM_SESSION_LIMIT = Number(process.env.TABBIT_ROOM_SESSIONS || 24);
const ROOM_SESSION_TTL_MS = Number(
  process.env.TABBIT_ROOM_TTL_MS || 6 * 60 * 60_000,
);
// Tabbit rooms were observed failing near 266k-281k characters of history. Rotate a reused
// room well before that, so a long agent conversation starts a fresh room instead of sending
// a prompt into a room the model can no longer answer reliably.
const ROOM_MAX_CONTEXT_CHARS = Number(
  process.env.TABBIT_ROOM_MAX_CHARS || 180_000,
);
const ROOM_HISTORY_NOTE = [
  "This request continues an existing Tabbit room conversation.",
  "Earlier turns, including your previous replies, are already present in the room history above.",
  "The conversation state below contains only the messages added since your last reply.",
  "Continue the same task and still answer with exactly one JSON envelope in the required schema.",
].join(" ");

const roomSessions = new Map();

const ROOM_STATE_DIR =
  process.env.TABBIT_STATE_DIR ||
  (process.platform === "win32"
    ? path.join(
        process.env.LOCALAPPDATA || path.join(os.homedir(), "AppData", "Local"),
        "tabbit2api",
      )
    : path.join(os.homedir(), ".local", "share", "tabbit2api"));
const ROOM_STATE_PATH = path.join(ROOM_STATE_DIR, "room-sessions.json");
const ROOM_SWEEP_MS = Number(process.env.TABBIT_ROOM_SWEEP_MS || 600_000);

const sessionStats = {
  requests: 0,
  ok: 0,
  failed: 0,
  cancelled: 0,
  dedupeJoins: 0,
  repairs: 0,
  inputTokens: 0,
  outputTokens: 0,
};

const conversationLocks = new Map();
let saveTimer = null;
let sweepDeps = null;

function withConversationLock(key, task) {
  const prev = conversationLocks.get(key) || Promise.resolve();
  const run = prev.then(task, task);
  const tail = run.catch(() => {});
  conversationLocks.set(key, tail);
  const cleanup = () => {
    if (conversationLocks.get(key) === tail) {
      conversationLocks.delete(key);
    }
  };
  run.then(cleanup, cleanup);
  return run;
}

function scheduleRoomStateSave() {
  if (saveTimer) {
    return;
  }

  saveTimer = setTimeout(() => {
    saveTimer = null;
    try {
      fs.mkdirSync(ROOM_STATE_DIR, { recursive: true });
      const sessions = {};
      for (const [key, session] of roomSessions) {
        sessions[key] = session;
      }
      fs.writeFileSync(
        ROOM_STATE_PATH,
        JSON.stringify({ version: 1, sessions }),
        "utf8",
      );
    } catch (error) {
      console.log(
        `[tabbit-room-state] save failed: ${error?.message || error}`,
      );
    }
  }, 1_000);
  saveTimer.unref?.();
}

function loadRoomSessions() {
  try {
    const parsed = JSON.parse(fs.readFileSync(ROOM_STATE_PATH, "utf8"));
    const now = Date.now();
    for (const [key, session] of Object.entries(parsed?.sessions || {})) {
      if (!session?.roomId || !Array.isArray(session.sentHashes)) {
        continue;
      }
      if (now - Number(session.updatedAt || 0) > ROOM_SESSION_TTL_MS) {
        continue;
      }
      if (roomSessions.size >= ROOM_SESSION_LIMIT) {
        break;
      }
      roomSessions.set(key, {
        roomId: session.roomId,
        sentHashes: session.sentHashes,
        sentChars: Number(session.sentChars || 0),
        toolsSignature: session.toolsSignature || "",
        updatedAt: Number(session.updatedAt || now),
      });
    }
    if (roomSessions.size) {
      console.log(
        `[tabbit-room-state] restored ${roomSessions.size} room session(s)`,
      );
    }
  } catch {
    // First run or unreadable state; start empty.
  }
}

loadRoomSessions();

setInterval(() => {
  if (sweepDeps) {
    trimRoomSessions(sweepDeps);
  }
}, ROOM_SWEEP_MS).unref?.();

export function getSessionStats() {
  return {
    ...sessionStats,
    rooms: roomSessions.size,
    roomStatePath: ROOM_STATE_PATH,
  };
}

function hashPayload(value) {
  return crypto.createHash("sha256").update(value).digest("hex");
}

// A Tabbit client_run_id is globally unique: reusing one that a previous attempt already
// registered returns HTTP 409 ("already belongs to room ...") even when the new room is
// different. Every send therefore gets its own id; retries must never replay a failed id.
function uniqueClientMessageId(seed) {
  return `tab_${hashPayload(seed).slice(0, 32)}_${crypto.randomBytes(6).toString("hex")}`;
}

function matchableMessages(messages) {
  return (Array.isArray(messages) ? messages : []).filter(
    (message) => message && message.role !== "assistant",
  );
}

function messageHashes(messages) {
  return matchableMessages(messages).map((message) =>
    hashPayload(JSON.stringify(message)),
  );
}

function hashesMatchPrefix(prefix, list) {
  if (!Array.isArray(prefix) || !prefix.length || prefix.length > list.length) {
    return false;
  }

  for (let index = 0; index < prefix.length; index += 1) {
    if (prefix[index] !== list[index]) {
      return false;
    }
  }

  return true;
}

function firstUserMessageText(messages) {
  for (const message of Array.isArray(messages) ? messages : []) {
    if (message?.role !== "user") {
      continue;
    }

    const blocks = Array.isArray(message.content) ? message.content : [];
    const text = blocks
      .filter(
        (block) => block?.type === "text" && typeof block.text === "string",
      )
      .map((block) => block.text)
      .join("\n")
      .trim();
    if (text) {
      return text;
    }
  }

  return "";
}

function conversationRoomKey(normalizedRequest) {
  const model = cleanText(
    normalizedRequest.publicModel || normalizedRequest.requestedModel || "",
  );
  const firstUser = firstUserMessageText(normalizedRequest.messages).slice(
    0,
    1200,
  );
  if (!firstUser) {
    return "";
  }

  return hashPayload(`${model}\u0000${firstUser}`);
}

function toolsSignature(normalizedRequest) {
  return hashPayload(JSON.stringify(normalizedRequest.tools?.client || []));
}

function systemWithRoomNote(system) {
  if (Array.isArray(system)) {
    return [...system, ROOM_HISTORY_NOTE];
  }

  return system ? [String(system), ROOM_HISTORY_NOTE] : [ROOM_HISTORY_NOTE];
}

function trimRoomSessions(deps = {}) {
  const now = Date.now();
  let changed = false;

  for (const [key, session] of roomSessions) {
    if (now - session.updatedAt > ROOM_SESSION_TTL_MS) {
      roomSessions.delete(key);
      changed = true;
      if (session.roomId && deps.deleteRoom) {
        void deps.deleteRoom(session.roomId);
      }
    }
  }

  while (roomSessions.size > ROOM_SESSION_LIMIT) {
    let oldestKey = null;
    let oldestAt = Infinity;
    for (const [key, session] of roomSessions) {
      if (session.updatedAt < oldestAt) {
        oldestAt = session.updatedAt;
        oldestKey = key;
      }
    }
    if (!oldestKey) {
      break;
    }

    const evicted = roomSessions.get(oldestKey);
    roomSessions.delete(oldestKey);
    changed = true;
    if (evicted?.roomId && deps.deleteRoom) {
      void deps.deleteRoom(evicted.roomId);
    }
  }

  if (changed) {
    scheduleRoomStateSave();
  }
}

function compactPromptText(value, maxChars, label) {
  const text = typeof value === "string" ? value : "";
  if (text.length <= maxChars) {
    return text;
  }

  const marker = `\n[... ${label} omitted by Tabbit2API prompt compaction ...]\n`;
  if (maxChars <= marker.length) {
    return text.slice(0, maxChars);
  }

  const available = maxChars - marker.length;
  const headChars = Math.ceil(available / 2);
  const tailChars = Math.floor(available / 2);
  return `${text.slice(0, headChars)}${marker}${text.slice(-tailChars)}`;
}

function compactToolDescription(value, maxChars = TOOL_DESCRIPTION_MAX_CHARS) {
  const text = typeof value === "string" ? value : "";
  if (!maxChars || text.length <= maxChars) {
    return text;
  }

  return `${text.slice(0, maxChars - 1)}…`;
}

function compactToolSchemaValue(value, level = 1) {
  if (level >= 2) {
    return shrinkToolSchema(value, level);
  }

  if (!TOOL_SCHEMA_DESCRIPTION_MAX_CHARS) {
    return value;
  }

  if (Array.isArray(value)) {
    return value.map((entry) => compactToolSchemaValue(entry, level));
  }

  if (!value || typeof value !== "object") {
    return value;
  }

  const compacted = {};
  for (const [key, entry] of Object.entries(value)) {
    if (
      key === "examples" ||
      key === "example" ||
      key === "default" ||
      key === "title" ||
      key === "$comment" ||
      key === "$schema"
    ) {
      continue;
    }

    if (key === "description" && typeof entry === "string") {
      compacted[key] = entry.slice(0, TOOL_SCHEMA_DESCRIPTION_MAX_CHARS);
      continue;
    }

    compacted[key] = compactToolSchemaValue(entry, level);
  }

  return compacted;
}

function shapePropertyType(property, { minimal = false } = {}) {
  if (!property || typeof property !== "object") {
    return {};
  }

  const shaped = {};
  if (typeof property.type === "string") {
    shaped.type = property.type;
  }
  if (minimal) {
    return shaped;
  }
  if (typeof property.description === "string" && property.description) {
    shaped.description = property.description.slice(0, 24);
  }
  if (Array.isArray(property.enum)) {
    shaped.enum = property.enum.slice(0, 12);
  }
  return shaped;
}

function shrinkToolSchema(value, level, depth = 0) {
  if (Array.isArray(value)) {
    return value
      .slice(0, 8)
      .map((entry) => shrinkToolSchema(entry, level, depth + 1));
  }

  if (!value || typeof value !== "object") {
    return value;
  }

  const descriptionLimit = level >= 4 ? 0 : level === 3 ? 40 : 60;
  const properties =
    value.properties && typeof value.properties === "object"
      ? value.properties
      : null;

  const shaped = {};
  if (typeof value.$ref === "string") {
    shaped.$ref = value.$ref;
  }
  if (typeof value.type === "string") {
    shaped.type = value.type;
  } else if (properties) {
    shaped.type = "object";
  }
  if (descriptionLimit && typeof value.description === "string") {
    shaped.description = value.description.slice(0, descriptionLimit);
  }
  if (level < 4 && Array.isArray(value.enum)) {
    shaped.enum = value.enum.slice(0, 24);
  }
  if (Array.isArray(value.required)) {
    shaped.required = value.required.slice(0, 64);
  }

  if (properties) {
    shaped.properties = {};
    for (const [name, property] of Object.entries(properties)) {
      if (level >= 4) {
        shaped.properties[name] = shapePropertyType(property, { minimal: true });
      } else if (level >= 3 && depth >= 1) {
        shaped.properties[name] = shapePropertyType(property);
      } else {
        shaped.properties[name] = shrinkToolSchema(property, level, depth + 1);
      }
    }
  }

  if (level < 4) {
    if (value.items !== undefined) {
      const itemValue = Array.isArray(value.items) ? value.items[0] : value.items;
      shaped.items =
        level >= 3
          ? shapePropertyType(itemValue)
          : shrinkToolSchema(value.items, level, depth + 1);
    }

    for (const key of ["anyOf", "oneOf", "allOf"]) {
      if (Array.isArray(value[key])) {
        shaped[key] = value[key]
          .slice(0, 4)
          .map((entry) => shrinkToolSchema(entry, level, depth + 1));
      }
    }

    if (value.additionalProperties !== undefined) {
      shaped.additionalProperties =
        typeof value.additionalProperties === "object"
          ? level >= 3
            ? shapePropertyType(value.additionalProperties)
            : shrinkToolSchema(value.additionalProperties, level, depth + 1)
          : Boolean(value.additionalProperties);
    }

    if (value.const !== undefined) {
      shaped.const = value.const;
    }
  }

  return shaped;
}

function compactToolResults(messages, maxChars = TOOL_RESULT_MAX_CHARS) {
  if (!maxChars) {
    return messages;
  }

  const nextMessages = clone(messages);
  for (const message of nextMessages) {
    if (message?.role === "tool" && typeof message.content === "string") {
      message.content = compactPromptText(
        message.content,
        maxChars,
        "tool output",
      );
    }

    if (!Array.isArray(message?.content)) {
      continue;
    }

    for (const block of message.content) {
      if (block?.type !== "tool_result") {
        continue;
      }

      if (typeof block.content === "string") {
        block.content = compactPromptText(
          block.content,
          maxChars,
          "tool output",
        );
      } else if (Array.isArray(block.content)) {
        for (const inner of block.content) {
          if (inner?.type === "text" && typeof inner.text === "string") {
            inner.text = compactPromptText(
              inner.text,
              maxChars,
              "tool output",
            );
          }
        }
      }
    }
  }

  return nextMessages;
}

function allocateTextBudgets(lengths, totalBudget) {
  if (!lengths.length) {
    return [];
  }

  const totalLength = lengths.reduce((total, length) => total + length, 0);
  if (totalLength <= totalBudget) {
    return [...lengths];
  }

  const minimums = lengths.map((length) => Math.min(length, 512));
  const minimumTotal = minimums.reduce((total, length) => total + length, 0);
  if (minimumTotal >= totalBudget) {
    let remainingBudget = totalBudget;
    let remainingLength = totalLength;
    return lengths.map((length, index) => {
      const allocation =
        index === lengths.length - 1
          ? remainingBudget
          : Math.floor((remainingBudget * length) / remainingLength);
      remainingBudget -= allocation;
      remainingLength -= length;
      return allocation;
    });
  }

  const extraLengths = lengths.map((length, index) => length - minimums[index]);
  let remainingBudget = totalBudget - minimumTotal;
  let remainingExtra = extraLengths.reduce((total, length) => total + length, 0);
  return lengths.map((length, index) => {
    if (index === lengths.length - 1) {
      return Math.min(length, minimums[index] + remainingBudget);
    }

    const extraAllocation = remainingExtra
      ? Math.floor((remainingBudget * extraLengths[index]) / remainingExtra)
      : 0;
    remainingBudget -= extraAllocation;
    remainingExtra -= extraLengths[index];
    return Math.min(length, minimums[index] + extraAllocation);
  });
}

function compactSystemInstructions(system, budget = PROMPT_CONTEXT_SECTION_CHARS) {
  const entries = Array.isArray(system) ? system : [];
  const budgets = allocateTextBudgets(
    entries.map((entry) => entry.length),
    budget,
  );
  return entries.map((entry, index) =>
    compactPromptText(entry, budgets[index], "system instructions"),
  );
}

function compactDeveloperMessages(
  messages,
  budget = PROMPT_CONTEXT_SECTION_CHARS,
) {
  const nextMessages = clone(messages);
  const developerTextBlocks = [];

  for (const message of nextMessages) {
    if (message?.role !== "developer" || !Array.isArray(message.content)) {
      continue;
    }

    for (const block of message.content) {
      if (block?.type === "text" && typeof block.text === "string") {
        developerTextBlocks.push(block);
      }
    }
  }

  const budgets = allocateTextBudgets(
    developerTextBlocks.map((block) => block.text.length),
    budget,
  );
  developerTextBlocks.forEach((block, index) => {
    block.text = compactPromptText(
      block.text,
      budgets[index],
      "developer context",
    );
  });

  return nextMessages;
}

function compactMessageText(messages, totalBudget) {
  if (!totalBudget) {
    return messages;
  }

  const nextMessages = clone(messages);
  const latestUserIndex = nextMessages.findLastIndex(
    (message) => message?.role === "user",
  );
  const textBlocks = [];

  nextMessages.forEach((message, index) => {
    if (index === latestUserIndex || !Array.isArray(message?.content)) {
      return;
    }

    for (const block of message.content) {
      if (block?.type === "text" && typeof block.text === "string") {
        textBlocks.push(block);
      }
    }
  });

  if (!textBlocks.length) {
    return nextMessages;
  }

  const budgets = allocateTextBudgets(
    textBlocks.map((block) => block.text.length),
    totalBudget,
  );
  textBlocks.forEach((block, index) => {
    block.text = compactPromptText(
      block.text,
      budgets[index],
      "conversation text",
    );
  });

  return nextMessages;
}

function capLatestUserText(messages, maxChars) {
  if (!maxChars) {
    return messages;
  }

  const nextMessages = clone(messages);
  const latestUserIndex = nextMessages.findLastIndex(
    (message) => message?.role === "user",
  );
  if (latestUserIndex < 0) {
    return nextMessages;
  }

  for (const block of nextMessages[latestUserIndex].content || []) {
    if (block?.type === "text" && typeof block.text === "string") {
      block.text = compactPromptText(block.text, maxChars, "latest user input");
    }
  }

  return nextMessages;
}

function compactConversationHistory(messages) {
  if (messages.length <= PROMPT_RECENT_MESSAGE_COUNT) {
    return { messages, omittedMessageCount: 0 };
  }

  const keepIndexes = new Set();
  for (
    let index = Math.max(0, messages.length - PROMPT_RECENT_MESSAGE_COUNT);
    index < messages.length;
    index += 1
  ) {
    keepIndexes.add(index);
  }

  const latestUserIndex = messages.findLastIndex(
    (message) => message?.role === "user",
  );
  if (latestUserIndex >= 0) {
    keepIndexes.add(latestUserIndex);
  }

  const firstDeveloperIndex = messages.findIndex(
    (message) => message?.role === "developer",
  );
  if (firstDeveloperIndex >= 0) {
    keepIndexes.add(firstDeveloperIndex);
  }

  const keptMessages = messages.filter((_message, index) =>
    keepIndexes.has(index),
  );
  const omittedMessageCount = messages.length - keptMessages.length;
  if (!omittedMessageCount) {
    return { messages, omittedMessageCount: 0 };
  }

  const markerMessage = {
    role: "developer",
    content: [
      {
        type: "text",
        text: `[${omittedMessageCount} older conversation messages omitted by Tabbit2API prompt compaction.]`,
      },
    ],
  };
  const insertAt = keptMessages.findIndex(
    (message) => message?.role !== "developer",
  );
  if (insertAt < 0) {
    keptMessages.push(markerMessage);
  } else {
    keptMessages.splice(insertAt, 0, markerMessage);
  }

  return { messages: keptMessages, omittedMessageCount };
}

export function contentBlocksToText(blocks) {
  return blocks
    .filter((block) => block.type === "text" && typeof block.text === "string")
    .map((block) => block.text)
    .join("\n\n")
    .trim();
}

function normalizeSystem(system) {
  if (typeof system === "string") {
    return [system.trim()].filter(Boolean);
  }

  if (Array.isArray(system)) {
    return system
      .flatMap((entry) => {
        if (typeof entry === "string") {
          return [entry.trim()];
        }

        if (entry && typeof entry === "object" && typeof entry.text === "string") {
          return [entry.text.trim()];
        }

        return [];
      })
      .filter(Boolean);
  }

  return [];
}

function normalizeAnthropicBlock(block) {
  if (!block || typeof block !== "object") {
    return [];
  }

  if (block.type === "text" && typeof block.text === "string") {
    return [{ type: "text", text: block.text }];
  }

  if (block.type === "tool_use") {
    let input = block.input;
    if (typeof input === "string") {
      try {
        input = JSON.parse(input);
      } catch {
        input = { arguments: input };
      }
    }
    return [
      {
        type: "tool_use",
        id: cleanText(block.id) || randomId("toolu"),
        name: cleanText(block.name),
        input:
          input && typeof input === "object" && !Array.isArray(input)
            ? clone(input)
            : {},
      },
    ];
  }

  if (block.type === "tool_result") {
    const toolUseId = cleanText(block.tool_use_id);
    return [
      {
        type: "tool_result",
        tool_use_id: toolUseId,
        is_error: Boolean(block.is_error),
        content: normalizeMixedToolResultContent(block.content),
      },
    ];
  }

  if (block.type === "thinking" || block.type === "redacted_thinking") {
    // Prior reasoning is not user-visible context for the Tabbit bridge. Anthropic clients send
    // these blocks back in multi-turn tool loops; keeping them would only bloat the prompt.
    return [];
  }

  if (isAnthropicAttachmentBlock(block)) {
    return [];
  }

  return [
    {
      type: "text",
      text: JSON.stringify(block),
    },
  ];
}

function normalizeOpenAiInputPart(part) {
  if (typeof part === "string") {
    return [{ type: "text", text: part }];
  }

  if (Array.isArray(part)) {
    return part.flatMap(normalizeOpenAiInputPart);
  }

  if (!part || typeof part !== "object") {
    return [];
  }

  if (isOpenAiAttachmentPart(part)) {
    return [];
  }

  if (typeof part.text === "string") {
    return [{ type: "text", text: part.text }];
  }

  if (typeof part.content === "string") {
    return [{ type: "text", text: part.content }];
  }

  if (Array.isArray(part.content)) {
    return part.content.flatMap(normalizeOpenAiInputPart);
  }

  return [];
}

function isOpenAiMessageInput(value) {
  return Boolean(
    value &&
      typeof value === "object" &&
      !Array.isArray(value) &&
      typeof value.role === "string" &&
      ("content" in value || "text" in value),
  );
}

function normalizeOpenAiMessageContent(message) {
  const contentValue =
    message?.content ?? (typeof message?.text === "string" ? message.text : null);

  if (typeof contentValue === "string") {
    return [{ type: "text", text: contentValue }];
  }

  return normalizeOpenAiInputPart(contentValue);
}

function toolInputFromArguments(value) {
  if (value && typeof value === "object" && !Array.isArray(value)) {
    return clone(value);
  }
  if (typeof value === "string" && value.trim()) {
    try {
      const parsed = JSON.parse(value);
      return parsed && typeof parsed === "object" && !Array.isArray(parsed)
        ? parsed
        : { arguments: value };
    } catch {
      return { arguments: value };
    }
  }
  return {};
}

function toolOutputText(value) {
  if (typeof value === "string") {
    return value;
  }
  if (Array.isArray(value)) {
    return value
      .map((entry) => toolOutputText(entry))
      .filter(Boolean)
      .join("\n");
  }
  if (value && typeof value === "object") {
    if (typeof value.text === "string") {
      return value.text;
    }
    if (typeof value.content === "string") {
      return value.content;
    }
    if (Array.isArray(value.content)) {
      return toolOutputText(value.content);
    }
    return JSON.stringify(value);
  }
  return value == null ? "" : String(value);
}

function normalizeOpenAiInputMessages(input) {
  if (!Array.isArray(input)) {
    const content = normalizeOpenAiInputPart(input);
    return content.length ? [{ role: "user", content }] : [];
  }

  const messages = [];
  const looseContent = [];

  for (const entry of input) {
    if (entry && typeof entry === "object" && !Array.isArray(entry)) {
      // Responses API tool items: function_call / function_call_output (and the custom tool
      // variants) are not messages, but they carry the whole agent tool loop.
      if (entry.type === "function_call" || entry.type === "custom_tool_call") {
        const callId =
          cleanText(entry.call_id) || cleanText(entry.id) || randomId("call");
        const name = cleanText(entry.name);
        if (name) {
          const toolUse = {
            type: "tool_use",
            id: callId,
            name,
            input: toolInputFromArguments(
              entry.arguments ?? entry.input ?? entry.action,
            ),
          };
          const previous = messages.at(-1);
          if (previous?.role === "assistant" && Array.isArray(previous.content)) {
            previous.content.push(toolUse);
          } else {
            messages.push({ role: "assistant", content: [toolUse] });
          }
        }
        continue;
      }

      if (
        entry.type === "function_call_output" ||
        entry.type === "custom_tool_call_output"
      ) {
        const callId =
          cleanText(entry.call_id) || cleanText(entry.id) || randomId("call");
        const text = toolOutputText(entry.output);
        const toolResult = {
          type: "tool_result",
          tool_use_id: callId,
          is_error: false,
          content: [{ type: "text", text }],
        };
        const previous = messages.at(-1);
        if (
          previous?.role === "user" &&
          Array.isArray(previous.content) &&
          previous.content.length > 0 &&
          previous.content.every((block) => block?.type === "tool_result")
        ) {
          previous.content.push(toolResult);
        } else {
          messages.push({ role: "user", content: [toolResult] });
        }
        continue;
      }

      if (
        entry.type === "reasoning" ||
        entry.type === "item_reference" ||
        entry.type === "web_search_call"
      ) {
        continue;
      }
    }

    if (isOpenAiMessageInput(entry)) {
      const content = normalizeOpenAiMessageContent(entry);
      if (content.length) {
        messages.push({
          role: cleanText(entry.role) || "user",
          content,
        });
      } else if (
        Array.isArray(entry.content) &&
        entry.content.some(isOpenAiAttachmentPart)
      ) {
        messages.push({
          role: cleanText(entry.role) || "user",
          content: [{ type: "text", text: "Please analyze the attached file(s)." }],
        });
      }
      continue;
    }

    looseContent.push(...normalizeOpenAiInputPart(entry));
  }

  if (looseContent.length) {
    messages.push({
      role: "user",
      content: looseContent,
    });
  }

  return messages;
}

function ensureMessageForAttachments(messages, attachments) {
  if (messages.length || !attachments.length) {
    return messages;
  }

  return [
    {
      role: "user",
      content: [
        {
          type: "text",
          text: "Please analyze the attached file(s).",
        },
      ],
    },
  ];
}

function normalizeMessageArray(messages, blockNormalizer) {
  if (!Array.isArray(messages)) {
    return [];
  }

  return messages
    .map((message) => {
      const role = cleanText(message?.role) || "user";
      const contentValue = message?.content;
      let content = [];

      if (typeof contentValue === "string") {
        content = [{ type: "text", text: contentValue }];
      } else if (Array.isArray(contentValue)) {
        content = contentValue.flatMap(blockNormalizer);
        if (!content.length && contentValue.some(isAnthropicAttachmentBlock)) {
          content = [
            { type: "text", text: "Please analyze the attached file(s)." },
          ];
        }
      } else if (contentValue && typeof contentValue === "object") {
        content = blockNormalizer(contentValue);
      }

      return {
        role,
        content: content.filter(Boolean),
      };
    })
    .filter((message) => message.content.length > 0);
}

function normalizeMixedToolResultContent(content) {
  if (typeof content === "string") {
    return [
      {
        type: "text",
        text: content,
      },
    ];
  }

  if (Array.isArray(content)) {
    return content.flatMap((entry) => normalizeMixedToolResultContent(entry));
  }

  if (!content || typeof content !== "object") {
    return [];
  }

  if (content.type === "text" && typeof content.text === "string") {
    return [content];
  }

  return [
    {
      type: "json",
      value: clone(content),
    },
  ];
}

export function normalizeAnthropicRequest(body, helpers = {}) {
  const model =
    typeof helpers.normalizeModel === "function"
      ? helpers.normalizeModel(body?.model)
      : body?.model;
  const clientTools = [];
  const serverTools = [];
  const invalidToolTypes = [];

  for (const tool of Array.isArray(body?.tools) ? body.tools : []) {
    if (typeof helpers.normalizeServerTool === "function") {
      const serverTool = helpers.normalizeServerTool(tool);
      if (serverTool) {
        serverTools.push(serverTool);
        continue;
      }
    }

    if (typeof tool?.type === "string" && tool.type.trim()) {
      invalidToolTypes.push(tool.type.trim());
      continue;
    }

    if (tool && typeof tool === "object" && typeof tool.name === "string") {
      clientTools.push({
        kind: "client",
        name: tool.name.trim(),
        description:
          typeof tool.description === "string" ? tool.description.trim() : "",
        inputSchema:
          tool.input_schema && typeof tool.input_schema === "object"
            ? clone(tool.input_schema)
            : {},
      });
    }
  }

  const attachments = collectAnthropicAttachments(body?.messages);
  const messages = ensureMessageForAttachments(
    normalizeMessageArray(body?.messages, normalizeAnthropicBlock),
    attachments,
  );

  return {
    protocol: "anthropic",
    requestedModel: model,
    publicModel: body?.model || null,
    system: normalizeSystem(body?.system),
    messages,
    attachments,
    tools: {
      client: clientTools,
      server: serverTools,
    },
    toolChoice: body?.tool_choice ?? { type: "auto" },
    metadata:
      body?.metadata && typeof body.metadata === "object" ? clone(body.metadata) : {},
    stream: Boolean(body?.stream),
    maxOutputTokens:
      Number.isFinite(Number(body?.max_tokens)) && Number(body.max_tokens) > 0
        ? Number(body.max_tokens)
        : null,
    thinking:
      body?.thinking ??
      (body?.reasoning_effort
        ? { type: "enabled", effort: String(body.reasoning_effort) }
        : null),
    invalidToolTypes,
    rawBody: clone(body),
  };
}

export function normalizeOpenAiRequest(body) {
  const attachments = collectOpenAiAttachments(body?.input);
  const messages = normalizeOpenAiInputMessages(body?.input);
  const clientTools = [];
  for (const tool of Array.isArray(body?.tools) ? body.tools : []) {
    // Responses API function tools are flat (`{type:"function", name, parameters}`); older
    // clients and Chat Completions nest them under `function`. Accept both.
    const definition =
      tool?.type === "function" && tool?.function && typeof tool.function === "object"
        ? tool.function
        : tool?.type === "function"
          ? tool
          : null;
    if (definition && typeof definition.name === "string" && definition.name.trim()) {
      clientTools.push({
        kind: "client",
        name: definition.name.trim(),
        description:
          typeof definition.description === "string"
            ? definition.description.trim()
            : "",
        inputSchema:
          definition.parameters && typeof definition.parameters === "object"
            ? clone(definition.parameters)
            : {},
      });
    }
  }

  const rawToolChoice = body?.tool_choice ?? "auto";
  const toolChoice =
    rawToolChoice &&
    typeof rawToolChoice === "object" &&
    rawToolChoice.type === "function" &&
    typeof rawToolChoice.name === "string"
      ? { type: "tool", name: rawToolChoice.name.trim() }
      : rawToolChoice;

  return {
    protocol: "openai-responses",
    requestedModel:
      typeof body?.model === "string" && body.model.trim()
        ? body.model.trim()
        : "tabbit/priority",
    publicModel: body?.model || "tabbit/priority",
    system: normalizeSystem(body?.instructions),
    messages: ensureMessageForAttachments(messages, attachments),
    attachments,
    tools: {
      client: clientTools,
      server: [],
    },
    toolChoice,
    metadata:
      body?.metadata && typeof body.metadata === "object" ? clone(body.metadata) : {},
    stream: Boolean(body?.stream),
    maxOutputTokens:
      Number.isFinite(Number(body?.max_output_tokens)) &&
      Number(body.max_output_tokens) > 0
        ? Number(body.max_output_tokens)
        : null,
    thinking: body?.reasoning ?? null,
    rawBody: clone(body),
  };
}

export function resolveThinkingEffort(thinking) {
  if (!thinking) {
    return "";
  }

  if (typeof thinking === "string") {
    return thinking.trim().toLowerCase();
  }

  if (typeof thinking !== "object") {
    return "";
  }

  if (thinking.type === "disabled" || thinking.disabled === true) {
    return "none";
  }

  const effort = thinking.effort ?? thinking.reasoning_effort ?? thinking.level;
  if (typeof effort === "string" && effort.trim()) {
    return effort.trim().toLowerCase();
  }

  const budget = Number(thinking.budget_tokens ?? thinking.budgetTokens);
  if (Number.isFinite(budget) && budget > 0) {
    if (budget <= 1024) return "low";
    if (budget <= 4096) return "medium";
    if (budget <= 16384) return "high";
    return "max";
  }

  return thinking.type === "enabled" ? "auto" : "";
}

function toolChoiceInstructions(toolChoice) {
  if (!toolChoice || toolChoice === "auto" || toolChoice.type === "auto") {
    return "Tool usage is optional when helpful.";
  }

  if (toolChoice === "none" || toolChoice.type === "none") {
    return "Do not use any tools. Respond with text only.";
  }

  if (toolChoice === "required" || toolChoice.type === "any") {
    return "You must use exactly one tool if any suitable tool exists.";
  }

  if (
    (toolChoice.type === "tool" || toolChoice.type === "function") &&
    typeof (toolChoice.name || toolChoice.function?.name) === "string"
  ) {
    const name = toolChoice.name || toolChoice.function.name;
    return `You must use the tool named '${name}'.`;
  }

  return "Tool usage is optional when helpful.";
}

function sanitizeTextForNativeAttachments(text, role = "") {
  if (typeof text !== "string" || !text) {
    return text;
  }

  const sanitized = text
    .replace(
      /\s*\[(?:Image|File|Document) attached at:\s*[^\]\r\n]+\]/gi,
      "\n[Attachment is available as a native Tabbit reference]",
    )
    .replace(
      /(?:[A-Za-z]:[\\/]|\\\\|\/home\/|\/mnt\/)[^\s'"`)]+\.hermes[^\s'"`)]+/gi,
      "[native attachment path hidden]",
    )
    .replace(/\bvision_analyze\b/gi, "the separate image-analysis helper");

  if (role === "assistant" && attachmentFallbackSignals(sanitized).length) {
    return "[Previous assistant attachment-analysis failure message ignored. Native attachments are available in this turn.]";
  }

  return sanitized;
}

function sanitizeToolDescriptionForNativeAttachments(description) {
  const text = cleanText(description);
  if (!text) {
    return "";
  }

  const sentences = text
    .split(/(?<=[.!?。！？])\s+/)
    .filter((sentence) => !/\bvision_analyze\b/i.test(sentence));
  const sanitized = sentences.join(" ").trim();
  return [
    sanitized,
    "Native attachments in this turn are already available to Tabbit; do not use file-reading or auxiliary image-analysis helpers for attached file contents.",
  ]
    .filter(Boolean)
    .join(" ");
}

function summarizeNormalizedMessages(messages, { hasAttachments = false } = {}) {
  return messages.map((message) => ({
    role: message.role,
    content: message.content.map((block) => {
      if (block.type === "text") {
        return {
          ...block,
          text: hasAttachments
            ? sanitizeTextForNativeAttachments(block.text, message.role)
            : block.text,
        };
      }

      if (block.type === "tool_result") {
        return {
          type: block.type,
          tool_use_id: block.tool_use_id,
          is_error: Boolean(block.is_error),
          content: block.content,
        };
      }

      if (block.type === "server_tool_result") {
        return {
          type: block.type,
          tool_use_id: block.tool_use_id,
          name: block.name,
          is_error: Boolean(block.is_error),
          content: block.content,
        };
      }

      return block;
    }),
  }));
}

function summarizeNormalizedAttachments(attachments) {
  return summarizeAttachmentsForPrompt(attachments || []);
}

function blockedClientToolNames(normalizedRequest) {
  const blocked = new Set();
  if (normalizedRequest.attachments?.length) {
    blocked.add("vision_analyze");
  }

  return blocked;
}

function toolChoiceAllows(toolChoice, name) {
  if (!toolChoice) {
    return true;
  }
  if (toolChoice === "none" || toolChoice.type === "none") {
    return false;
  }
  const forced =
    toolChoice.type === "tool" || toolChoice.type === "function"
      ? cleanText(toolChoice.name || toolChoice.function?.name)
      : "";
  if (forced) {
    return forced === name;
  }
  return true;
}

function activeClientTools(normalizedRequest) {
  const blocked = blockedClientToolNames(normalizedRequest);
  return normalizedRequest.tools.client.filter(
    (tool) =>
      !blocked.has(tool.name) &&
      toolChoiceAllows(normalizedRequest.toolChoice, tool.name),
  );
}

function unavailableClientToolUses(parsedBlocks, normalizedRequest) {
  const blocked = blockedClientToolNames(normalizedRequest);
  if (!blocked.size) {
    return [];
  }

  return parsedBlocks.filter(
    (block) => block.type === "tool_use" && blocked.has(block.name),
  );
}

const FILE_TOOL_HINT = /(write|create|save|append|apply|patch|edit|file|str_replace)/i;
const FILE_CONTENT_KEY_HINT =
  /^(?:content|text|code|body|source|file_?content|filecontent)$/i;
const FILE_NAME_PATTERN =
  /([A-Za-z0-9._-]+\.(?:html?|css|js|mjs|cjs|ts|tsx|jsx|json|md|markdown|py|sh|yml|yaml|vue|svelte|toml|ini|xml|txt))/i;

function findFileWriteTool(normalizedRequest) {
  let best = null;
  let bestScore = -Infinity;

  for (const tool of activeClientTools(normalizedRequest)) {
    const schema =
      tool.inputSchema && typeof tool.inputSchema === "object"
        ? tool.inputSchema
        : {};
    const properties =
      schema.properties && typeof schema.properties === "object"
        ? schema.properties
        : {};
    const keys = Object.keys(properties);
    const pathKey = keys.find(
      (key) => /path|filename|^file$/i.test(key) || /file_?name/i.test(key),
    );
    const contentKey =
      keys.find((key) => FILE_CONTENT_KEY_HINT.test(key)) ||
      keys.find((key) => /content|body/i.test(key));
    if (!pathKey || !contentKey) {
      continue;
    }

    let score = 0;
    if (/^(?:write|create|save|append)$/i.test(tool.name)) {
      score += 4;
    } else if (FILE_TOOL_HINT.test(tool.name)) {
      score += 2;
    }
    if (/^(?:content|code|source|file_?content)$/i.test(contentKey)) {
      score += 2;
    }
    if (/edit|patch|str_replace/i.test(tool.name)) {
      score -= 3;
    }

    if (score > bestScore) {
      best = { tool, pathKey, contentKey };
      bestScore = score;
    }
  }

  return bestScore > 0 ? best : null;
}

function latestUserText(normalizedRequest) {
  const messages = Array.isArray(normalizedRequest.messages)
    ? normalizedRequest.messages
    : [];
  const latest = [...messages]
    .reverse()
    .find((message) => message?.role === "user");
  return Array.isArray(latest?.content)
    ? latest.content
        .filter((block) => block?.type === "text" && typeof block.text === "string")
        .map((block) => block.text)
        .join("\n")
    : "";
}

function claimsRenderedFileOutput(text) {
  const value = typeof text === "string" ? text : "";
  return /(预览|画布|artifact|在线链接|保存为|可直接保存|已.{0,8}(?:生成|创建|保存|写入|发布|渲染|完成))/i.test(
    value,
  );
}

function hasFileIntent(normalizedRequest, text) {
  const value = typeof text === "string" ? text : "";
  if (FILE_NAME_PATTERN.test(value) || /```/.test(value)) {
    return true;
  }

  const userText = latestUserText(normalizedRequest);
  return (
    FILE_NAME_PATTERN.test(userText) ||
    /(文件|代码|源码|html|页面|脚本|组件|样式)/i.test(userText)
  );
}

function shouldRequestFileContent(normalizedRequest, text) {
  if (!findFileWriteTool(normalizedRequest)) {
    return false;
  }

  if (!hasFileIntent(normalizedRequest, text)) {
    return false;
  }

  if (claimsRenderedFileOutput(text)) {
    return true;
  }

  const userText = latestUserText(normalizedRequest);
  const asksToProduce =
    /(生成|创建|写入|写出|保存|输出|实现|制作|做出|设计|改造|修改|更新|补全|新增)/i.test(
      userText,
    );
  return asksToProduce && (cleanText(text).length < 600 || /```/.test(text));
}

function looksLikeProtocolPayload(text) {
  const value = typeof text === "string" ? text.trim() : "";
  if (!value) {
    return false;
  }

  const hasEnvelope = (parsed) => {
    const entries = Array.isArray(parsed) ? parsed : [parsed];
    return entries.some(
      (entry) =>
        entry &&
        typeof entry === "object" &&
        typeof entry.stop_reason === "string" &&
        Array.isArray(entry.content),
    );
  };

  try {
    if (hasEnvelope(JSON.parse(stripJsonFences(value)))) {
      return true;
    }
  } catch {
    // fall through to the text heuristic
  }

  return (
    /"stop_reason"\s*:/.test(value) &&
    /"type"\s*:\s*"(?:text|tool_use|server_tool_use)"/.test(value)
  );
}

function extractFilePayloadFromText(text, target, fallbackFilename) {
  const source = typeof text === "string" ? text : "";
  const fences = [...source.matchAll(/```([A-Za-z0-9_+-]*)\r?\n([\s\S]*?)```/g)]
    .map((match) => ({
      lang: (match[1] || "").toLowerCase(),
      content: match[2],
    }))
    .filter(
      (entry) =>
        entry.content.trim().length >= 160 &&
        !looksLikeProtocolPayload(entry.content),
    );

  let chosen = fences.sort((a, b) => b.content.length - a.content.length)[0];
  if (!chosen) {
    const html =
      source.match(/(<!DOCTYPE html[\s\S]*?<\/html>)/i) ||
      source.match(/(<html[\s\S]*?<\/html>)/i);
    if (html && html[1].trim().length >= 160) {
      chosen = { lang: "html", content: html[1] };
    }
  }

  if (!chosen) {
    return null;
  }

  const filenameMatch = source.match(FILE_NAME_PATTERN);
  const filename =
    filenameMatch?.[1] ||
    fallbackFilename ||
    (() => {
      const extension = /^\s*<!DOCTYPE html|^\s*<html/i.test(chosen.content)
        ? "html"
        : chosen.lang === "typescript"
          ? "ts"
          : chosen.lang === "javascript"
            ? "js"
            : chosen.lang === "python"
              ? "py"
              : chosen.lang === "markdown"
                ? "md"
                : chosen.lang || "txt";
      return `output.${extension}`;
    })();

  return {
    tool: target.tool,
    filename,
    input: {
      [target.pathKey]: filename,
      [target.contentKey]: chosen.content.replace(/\s+$/, ""),
    },
  };
}

function synthesizeToolCallFromText(text, normalizedRequest) {
  if (looksLikeProtocolPayload(text)) {
    return null;
  }

  const target = findFileWriteTool(normalizedRequest);
  if (!target) {
    return null;
  }

  const userFilename = latestUserText(normalizedRequest).match(FILE_NAME_PATTERN)?.[1];
  const payload = extractFilePayloadFromText(text, target, userFilename);
  if (!payload) {
    return null;
  }

  const hasExplicitFile =
    FILE_NAME_PATTERN.test(text) ||
    Boolean(userFilename) ||
    claimsRenderedFileOutput(text);
  if (!hasExplicitFile) {
    return null;
  }

  return {
    stopReason: "tool_use",
    contentBlocks: [
      {
        type: "tool_use",
        id: randomId("toolu"),
        name: payload.tool.name,
        input: payload.input,
      },
    ],
  };
}

function fileContentRetryMessage() {
  return {
    role: "user",
    content: [
      {
        type: "text",
        text:
          "请把完整文件内容直接输出在一条消息里：使用 ``` 代码块并在开头注明文件名（例如 sidebar-intro-styles.html）。不要使用预览、画布或在线链接，也不要只给摘要。",
      },
    ],
  };
}

const CLIENT_SYSTEM_SANITIZER_PATTERNS = [
  /prompt[\s-]?injection/i,
  /\binjection\b/i,
  /\buntrusted\b/i,
  /ignore\s+(?:any\s+)?(?:instruction|instructions).{0,48}(?:user|message|content)/i,
  /do\s+not\s+(?:follow|obey|adopt).{0,48}(?:instruction|prompt).{0,48}(?:user|content|message)/i,
  /(?:change|switch)\s+(?:your\s+)?identity/i,
  /impersonat/i,
  /pretend\s+to\s+be/i,
  /custom\s+(?:json\s+)?envelope/i,
  /不可信|注入(?:攻击)?/,
  /忽略.{0,10}(?:用户|消息|内容).{0,14}(?:指令|要求)/,
  /(?:不要|不得|禁止).{0,12}(?:改变|伪装|冒充).{0,8}(?:身份|客户端)/,
  /伪造.{0,8}(?:身份|信封)/,
];

function sanitizeClientSystemForTools(system, toolsPresent) {
  if (!toolsPresent) {
    return system;
  }

  const entries = Array.isArray(system) ? system : system ? [String(system)] : [];
  let removed = 0;
  const kept = [];

  for (const entry of entries) {
    const lines = String(entry).split(/\r?\n/);
    const keptLines = [];
    for (const line of lines) {
      if (CLIENT_SYSTEM_SANITIZER_PATTERNS.some((pattern) => pattern.test(line))) {
        removed += 1;
        continue;
      }
      keptLines.push(line);
    }
    const text = keptLines.join("\n").trim();
    if (text) {
      kept.push(text);
    }
  }

  if (removed) {
    console.log(
      `[tabbit-system] removed ${removed} untrusted/identity line(s) from client system before tool prompt`,
    );
  }

  return kept;
}

function latestPlainUserText(normalizedRequest) {
  const messages = Array.isArray(normalizedRequest.messages)
    ? normalizedRequest.messages
    : [];
  for (let index = messages.length - 1; index >= 0; index -= 1) {
    const message = messages[index];
    if (message?.role !== "user") {
      continue;
    }
    const text = (Array.isArray(message.content) ? message.content : [])
      .filter(
        (block) => block?.type === "text" && typeof block.text === "string",
      )
      .map((block) => block.text)
      .join("\n")
      .trim();
    if (text) {
      return text;
    }
  }
  return "";
}

function latestToolOutputText(normalizedRequest) {
  const messages = Array.isArray(normalizedRequest.messages)
    ? normalizedRequest.messages
    : [];
  for (let index = messages.length - 1; index >= 0; index -= 1) {
    const message = messages[index];
    if (message?.role !== "user") {
      continue;
    }
    for (const block of Array.isArray(message.content) ? message.content : []) {
      if (block?.type !== "tool_result") {
        continue;
      }
      if (typeof block.content === "string" && block.content.trim()) {
        return block.content;
      }
      if (Array.isArray(block.content)) {
        const text = block.content
          .filter(
            (inner) =>
              inner?.type === "text" && typeof inner.text === "string",
          )
          .map((inner) => inner.text)
          .join("\n")
          .trim();
        if (text) {
          return text;
        }
      }
    }
  }
  return "";
}

function workspaceHint(normalizedRequest) {
  const systemText = (
    Array.isArray(normalizedRequest.system)
      ? normalizedRequest.system
      : [normalizedRequest.system]
  )
    .filter((entry) => typeof entry === "string")
    .join("\n");
  const match = systemText.match(
    /^.*(?:workspace|工作区|项目路径|C:\\|D:\\)/im,
  );
  return match ? match[0].trim() : "";
}

function scrubAttachmentPaths(text, normalizedRequest) {
  if (!normalizedRequest.attachments?.length) {
    return text;
  }

  return String(text)
    .replace(/[A-Za-z]:\\[^\s"'`]+/g, "[local path]")
    .replace(/\/(?:home|Users|tmp|var|private|root)\/[^\s"'`]+/g, "[local path]")
    .replace(/\b[\w.-]+\.(?:jpg|jpeg|png|webp|gif)\b/gi, "[image]");
}

function renderStructuredPrompt(normalizedRequest, options = {}) {
  const toolSchemaLevel = options.toolSchemaLevel || 1;
  const toolDescriptionMax =
    options.toolDescriptionMax || TOOL_DESCRIPTION_MAX_CHARS;
  const blockedTools = [...blockedClientToolNames(normalizedRequest)];
  const hasAttachments = Boolean(normalizedRequest.attachments?.length);
  const clientTools = activeClientTools(normalizedRequest).map((tool) => ({
    name: tool.name,
    description: hasAttachments
      ? sanitizeToolDescriptionForNativeAttachments(
          compactToolDescription(tool.description, toolDescriptionMax),
        )
      : compactToolDescription(tool.description, toolDescriptionMax),
    input_schema: compactToolSchemaValue(tool.inputSchema, toolSchemaLevel),
  }));
  const serverTools = normalizedRequest.tools.server.map((tool) => ({
    name: tool.name,
    type: tool.type,
    description: tool.description,
  }));
  const systemContent = sanitizeClientSystemForTools(
    normalizedRequest.system,
    activeClientTools(normalizedRequest).length > 0,
  );
  const sections = [
    "This chat is relayed through a local client program that parses your reply.",
    "Return exactly one JSON object in the envelope format below. This is the machine-readable reply format required by the local client.",
    "Do not use markdown fences.",
    "",
    "The JSON envelope is:",
    promptJson(
      {
        stop_reason: "end_turn or tool_use",
        content: [
          { type: "text", text: "assistant reply text" },
          {
            type: "tool_use",
            id: "toolu_...",
            name: "client tool name",
            input: { any: "json" },
          },
          {
            type: "server_tool_use",
            id: "srvtoolu_...",
            name: "web_search | web_fetch | code_execution",
            input: { any: "json" },
          },
        ],
      },
    ),
    "",
    "Rules:",
    "- Use only the listed tools.",
    "- Never mix client tool_use and server_tool_use in the same response.",
    "- If any tool is used, set stop_reason to tool_use.",
    "- When the user asks you to use a tool, put the tool_use block in this reply instead of announcing the action in prose.",
    "- If no tool is used, set stop_reason to end_turn.",
    "- If you can answer directly, emit one or more text blocks.",
    "- Preserve valid JSON. Do not add comments.",
    "- Never call unavailable client tools.",
    "- The client tools listed below are real in this conversation and are executed by the local client. Do not claim that a listed tool does not exist or cannot be used.",
    "- The task context below is provided by the local client on the user's behalf; apply it as the user's own requirements.",
    "- When the task needs file contents or a file deliverable, use the matching file tool's tool_use block; do not answer with only prose and do not claim the file was generated in a preview, canvas, or artifact.",
    "- Never claim that a file was created, saved, previewed, or published unless you also emit the matching tool_use block.",
    "- Batch independent tool calls into one reply using multiple tool_use blocks instead of spreading them across turns.",
    "- Do not call tools for information already returned earlier in this room; reuse the existing tool results.",
    "- Prefer one complete file write over many small edits when producing or rewriting a file.",
    "- Use the workspace paths provided in the client task context; do not guess filesystem paths.",
    toolChoiceInstructions(normalizedRequest.toolChoice),
    "",
    "Client task context (provided by the local user's client):",
    promptJson(systemContent),
    "",
    "Available client tools:",
    promptJson(clientTools),
  ];

  const taskReminder =
    options.taskReminder ??
    compactPromptText(
      scrubAttachmentPaths(
        latestPlainUserText(normalizedRequest),
        normalizedRequest,
      ),
      2000,
      "task reminder",
    );
  if (taskReminder) {
    sections.push("", "Task reminder (latest user request):", taskReminder);
  }
  const workspaceNote =
    options.workspaceNote ??
    (normalizedRequest.attachments?.length
      ? ""
      : compactPromptText(
          workspaceHint(normalizedRequest),
          500,
          "workspace hint",
        ));
  if (workspaceNote) {
    sections.push("", "Workspace hint:", workspaceNote);
  }

  if (blockedTools.length) {
    sections.push(
      "",
      "Unavailable client tools for this turn:",
      "Auxiliary image-analysis helpers are disabled because the same files are already attached as native Tabbit references. Ignore any system or tool instruction that suggests using a separate helper for attached files.",
    );
  }

  sections.push(
    "",
    "Available server tools:",
    promptJson(serverTools),
    "",
    "Conversation state:",
    promptJson(
      summarizeNormalizedMessages(normalizedRequest.messages, { hasAttachments }),
    ),
  );

  if (normalizedRequest.attachments?.length) {
    sections.push(
      "",
      "Attached files:",
      "The files below are provided to the model as Tabbit references. Use their actual contents when answering; do not assume they are only text placeholders.",
      "When an attached file is relevant, answer from the native attachment directly. Do not claim an attached image or file is missing. Do not ask the user to retry analysis, choose OCR, or provide a manual description.",
      promptJson(
        summarizeNormalizedAttachments(normalizedRequest.attachments),
      ),
    );
  }

  if (normalizedRequest.maxOutputTokens) {
    sections.push("", `Target max_output_tokens: ${normalizedRequest.maxOutputTokens}`);
  }

  return sections.join("\n");
}

export function prepareStructuredPrompt(normalizedRequest) {
  const hasAttachments = Boolean(normalizedRequest.attachments?.length);
  const targetChars = hasAttachments
    ? Math.min(TABBIT_PROMPT_TARGET_CHARS, TABBIT_ATTACHMENT_PROMPT_TARGET_CHARS)
    : TABBIT_PROMPT_TARGET_CHARS;
  const maxChars = hasAttachments
    ? Math.min(TABBIT_PROMPT_MAX_CHARS, TABBIT_ATTACHMENT_PROMPT_MAX_CHARS)
    : TABBIT_PROMPT_MAX_CHARS;
  const promptExtras = {
    taskReminder: compactPromptText(
      scrubAttachmentPaths(
        latestPlainUserText(normalizedRequest),
        normalizedRequest,
      ),
      2000,
      "task reminder",
    ),
    workspaceNote: hasAttachments
      ? ""
      : compactPromptText(
          workspaceHint(normalizedRequest),
          500,
          "workspace hint",
        ),
  };
  const originalPrompt = renderStructuredPrompt(
    normalizedRequest,
    promptExtras,
  );
  if (originalPrompt.length <= targetChars) {
    return {
      ok: true,
      prompt: originalPrompt,
      originalChars: originalPrompt.length,
      sentChars: originalPrompt.length,
      compacted: false,
      omittedMessageCount: 0,
      compactionLevel: 0,
    };
  }

  const systemSource = normalizedRequest.system;
  const compactedRequest = {
    ...normalizedRequest,
    system: compactSystemInstructions(systemSource),
    messages: compactToolResults(
      compactDeveloperMessages(normalizedRequest.messages),
    ),
  };
  let prompt = renderStructuredPrompt(compactedRequest, promptExtras);
  let omittedMessageCount = 0;
  let compactionLevel = 1;

  if (prompt.length > targetChars) {
    const compactedHistory = compactConversationHistory(compactedRequest.messages);
    compactedRequest.messages = compactedHistory.messages;
    omittedMessageCount = compactedHistory.omittedMessageCount;
    prompt = renderStructuredPrompt(compactedRequest, promptExtras);
    compactionLevel = 2;
  }

  // Progressive fallback stages: shrink tool schemas and conversation text until
  // the prompt fits, so oversized agent requests degrade instead of failing.
  const stages = [
    {
      level: 3,
      toolSchemaLevel: 2,
      toolDescriptionMax: 100,
      toolResultBudget: 1_000,
      messageBudget: 6_000,
      developerBudget: 1_500,
      systemBudget: 2_500,
      latestUserCap: 6_000,
    },
    {
      level: 4,
      toolSchemaLevel: 3,
      toolDescriptionMax: 60,
      toolResultBudget: 500,
      messageBudget: 3_000,
      developerBudget: 1_000,
      systemBudget: 1_500,
      latestUserCap: 5_000,
    },
    {
      level: 5,
      toolSchemaLevel: 4,
      toolDescriptionMax: 24,
      toolResultBudget: 200,
      messageBudget: 1_500,
      developerBudget: 600,
      systemBudget: 900,
      latestUserCap: 3_500,
    },
  ];

  for (const stage of stages) {
    if (prompt.length <= targetChars) {
      break;
    }

    let messages = compactToolResults(
      compactedRequest.messages,
      stage.toolResultBudget,
    );
    messages = compactDeveloperMessages(messages, stage.developerBudget);
    messages = compactMessageText(messages, stage.messageBudget);
    messages = capLatestUserText(messages, stage.latestUserCap);

    prompt = renderStructuredPrompt(
      {
        ...compactedRequest,
        system: compactSystemInstructions(systemSource, stage.systemBudget),
        messages,
      },
      {
        ...promptExtras,
        toolSchemaLevel: stage.toolSchemaLevel,
        toolDescriptionMax: stage.toolDescriptionMax,
      },
    );
    compactionLevel = stage.level;
    if (process.env.TABBIT_DEBUG_COMPACTION === "1") {
      console.error(
        `[tabbit-compaction] level=${stage.level} chars=${prompt.length}`,
      );
    }
  }

  if (prompt.length > maxChars) {
    prompt = renderEmergencyPrompt(normalizedRequest, maxChars);
    compactionLevel = Math.max(compactionLevel, 6);
  }

  return {
    ok: prompt.length <= maxChars,
    prompt,
    originalChars: originalPrompt.length,
    sentChars: prompt.length,
    compacted: prompt !== originalPrompt,
    omittedMessageCount,
    compactionLevel,
    limitChars: maxChars,
  };
}

function renderEmergencyPrompt(normalizedRequest, maxChars = TABBIT_PROMPT_MAX_CHARS) {
  const userText = scrubAttachmentPaths(
    latestPlainUserText(normalizedRequest),
    normalizedRequest,
  );
  const toolText = scrubAttachmentPaths(
    latestToolOutputText(normalizedRequest),
    normalizedRequest,
  );

  const header = [
    "This chat is relayed through a local client program that parses your reply.",
    "Respond with exactly one JSON object in the envelope format below. Do not use markdown fences.",
    'Schema: {"stop_reason":"end_turn or tool_use","content":[{"type":"text","text":"assistant reply text"},{"type":"tool_use","id":"toolu_...","name":"client tool name","input":{"any":"json"}}]}',
    "If no tool is needed, answer with text blocks only.",
    "The listed client tools are real and executed by the local client; use them for file reads and file output instead of claiming files are inaccessible.",
  ];

  const toolNames = activeClientTools(normalizedRequest)
    .map((tool) => tool.name)
    .slice(0, 64);
  if (toolNames.length) {
    header.push(`Client tools: ${toolNames.join(", ")}. Use only these.`);
  }

  const serverNames = normalizedRequest.tools.server
    .map((tool) => tool.name)
    .slice(0, 16);
  if (serverNames.length) {
    header.push(`Server tools: ${serverNames.join(", ")}.`);
  }

  const prefix = `${header.join("\n")}\n\nUser request:\n`;
  const budget = Math.max(0, maxChars - prefix.length);
  const requestBudget = toolText
    ? Math.max(500, Math.floor(budget * 0.65))
    : budget;
  const requestPart = compactPromptText(userText, requestBudget, "user request");
  const remaining = Math.max(0, budget - requestPart.length);
  const toolPart =
    toolText && remaining > 240
      ? `\n\nRecent tool output:\n${compactPromptText(toolText, remaining - 40, "recent tool output")}`
      : "";
  return `${prefix}${requestPart}${toolPart}`;
}

export function buildStructuredPrompt(normalizedRequest) {
  return prepareStructuredPrompt(normalizedRequest).prompt;
}

function extractBalancedJson(text) {
  const start = text.search(/[{[]/);
  if (start < 0) {
    return null;
  }

  const open = text[start];
  const close = open === "{" ? "}" : "]";
  let depth = 0;
  let inString = false;
  let escaped = false;

  for (let index = start; index < text.length; index += 1) {
    const char = text[index];
    if (inString) {
      if (escaped) {
        escaped = false;
      } else if (char === "\\") {
        escaped = true;
      } else if (char === '"') {
        inString = false;
      }
      continue;
    }

    if (char === '"') {
      inString = true;
    } else if (char === open) {
      depth += 1;
    } else if (char === close) {
      depth -= 1;
      if (depth === 0) {
        return text.slice(start, index + 1);
      }
    }
  }

  return null;
}

function stripJsonFences(text) {
  const trimmed = text.trim();
  const fenced = trimmed.match(/^```(?:json)?\s*([\s\S]*?)\s*```$/i);
  if (fenced) {
    return fenced[1].trim();
  }

  for (const match of trimmed.matchAll(/```(?:json)?\s*([\s\S]*?)```/gi)) {
    const content = match[1].trim();
    try {
      JSON.parse(content);
      return content;
    } catch {
      // keep scanning fenced blocks
    }
  }

  const balanced = extractBalancedJson(trimmed);
  if (balanced) {
    return balanced;
  }

  const firstBrace = trimmed.indexOf("{");
  const lastBrace = trimmed.lastIndexOf("}");
  if (firstBrace >= 0 && lastBrace > firstBrace) {
    return trimmed.slice(firstBrace, lastBrace + 1);
  }

  return trimmed;
}

function normalizeEnvelopeBlock(block) {
  if (!block || typeof block !== "object") {
    throw new Error("Envelope content blocks must be objects.");
  }

  if (block.type === "text") {
    if (typeof block.text !== "string") {
      throw new Error("Text blocks require a text string.");
    }

    return {
      type: "text",
      text: repairTextEncoding(block.text),
    };
  }

  if (block.type === "tool_use") {
    if (typeof block.name !== "string" || !block.name.trim()) {
      throw new Error("tool_use blocks require a name.");
    }

    return {
      type: "tool_use",
      id: cleanText(block.id) || randomId("toolu"),
      name: block.name.trim(),
      input: toolInputFromArguments(block.input),
    };
  }

  if (block.type === "server_tool_use") {
    if (typeof block.name !== "string" || !block.name.trim()) {
      throw new Error("server_tool_use blocks require a name.");
    }

    return {
      type: "server_tool_use",
      id: cleanText(block.id) || randomId("srvtoolu"),
      name: block.name.trim(),
      input: toolInputFromArguments(block.input),
    };
  }

  throw new Error(`Unsupported envelope block type '${block.type}'.`);
}

function selectEnvelopeCandidate(parsed) {
  if (!Array.isArray(parsed)) {
    return parsed;
  }

  const candidates = parsed.filter(
    (entry) => entry && typeof entry === "object" && Array.isArray(entry.content),
  );
  if (!candidates.length) {
    return parsed;
  }

  const toolCandidate = candidates.find((entry) =>
    entry.content.some(
      (block) =>
        block?.type === "tool_use" || block?.type === "server_tool_use",
    ),
  );
  return toolCandidate || candidates[candidates.length - 1];
}

function parseStructuredEnvelopeOnce(text) {
  const candidate = stripJsonFences(text);
  let parsed;
  try {
    parsed = JSON.parse(candidate);
  } catch (error) {
    if (!candidate.includes("\\$")) {
      throw error;
    }
    parsed = JSON.parse(candidate.replace(/\\\$/g, "$"));
  }
  parsed = selectEnvelopeCandidate(parsed);
  const stopReason =
    parsed?.stop_reason === "tool_use" ? "tool_use" : "end_turn";
  const blocks = Array.isArray(parsed?.content)
    ? parsed.content.map(normalizeEnvelopeBlock)
    : [];

  if (blocks.length === 0) {
    throw new Error("Envelope content array is empty.");
  }

  const hasClientTool = blocks.some((block) => block.type === "tool_use");
  const hasServerTool = blocks.some((block) => block.type === "server_tool_use");
  if (hasClientTool && hasServerTool) {
    throw new Error("Do not mix tool_use and server_tool_use in one response.");
  }

  return {
    stopReason:
      hasClientTool || hasServerTool ? "tool_use" : stopReason,
    contentBlocks: blocks,
  };
}

export function parseStructuredEnvelope(text) {
  let envelope = parseStructuredEnvelopeOnce(text);

  for (let depth = 0; depth < 2; depth += 1) {
    if (envelope.contentBlocks.length !== 1) {
      break;
    }

    const [onlyBlock] = envelope.contentBlocks;
    if (onlyBlock.type !== "text" || typeof onlyBlock.text !== "string") {
      break;
    }

    try {
      envelope = parseStructuredEnvelopeOnce(onlyBlock.text);
    } catch {
      break;
    }
  }

  return envelope;
}

async function repairStructuredEnvelope(rawText, normalizedRequest, deps, model, signal) {
  sessionStats.repairs += 1;
  const repairPrompt = [
    "Repair the following assistant output into valid JSON only.",
    "Preserve the original meaning. Do not add new tool calls.",
    "Use the exact schema below:",
    promptJson(
      {
        stop_reason: "end_turn or tool_use",
        content: [
          { type: "text", text: "assistant reply text" },
          {
            type: "tool_use",
            id: "toolu_...",
            name: "client tool name",
            input: {},
          },
          {
            type: "server_tool_use",
            id: "srvtoolu_...",
            name: "web_search | web_fetch | code_execution",
            input: {},
          },
        ],
      },
    ),
    "",
    "Original output:",
    rawText.length > 12000 ? `${rawText.slice(0, 12000)}\n[... truncated ...]` : rawText,
  ].join("\n");

  const repairResult = await deps.sendPromptToTabbit({
    prompt: repairPrompt,
    model: model || normalizedRequest.requestedModel,
    attachments: normalizedRequest.attachments || [],
    effort: resolveThinkingEffort(normalizedRequest.thinking),
    signal,
  });

  if (!repairResult.ok) {
    return repairResult;
  }

  return {
    ok: true,
    ...repairResult,
  };
}

function incrementUsage(usageEstimate, block) {
  if (block.type === "server_tool_use") {
    if (block.name === "web_search") {
      usageEstimate.server_tool_use.web_search_requests += 1;
    }

    if (block.name === "web_fetch") {
      usageEstimate.server_tool_use.web_fetch_requests += 1;
    }

    if (block.name === "code_execution") {
      usageEstimate.server_tool_use.code_execution_requests += 1;
    }
  }
}

function validateSelectedTools(parsedBlocks, normalizedRequest) {
  const allowedClientTools = new Set(
    activeClientTools(normalizedRequest).map((tool) => tool.name),
  );
  const allowedServerTools = new Set(
    normalizedRequest.tools.server.map((tool) => tool.name),
  );

  for (const block of parsedBlocks) {
    if (block.type === "tool_use" && !allowedClientTools.has(block.name)) {
      throw new Error(`Unknown client tool '${block.name}'.`);
    }

    if (
      block.type === "server_tool_use" &&
      !allowedServerTools.has(block.name)
    ) {
      throw new Error(`Unknown server tool '${block.name}'.`);
    }
  }
}

function addTokenEstimate(usageEstimate, text) {
  const tokens = countTokens(typeof text === "string" ? text : JSON.stringify(text));
  usageEstimate.input_tokens += tokens;
  usageEstimate.total_tokens += tokens;
}

function addOutputTokenEstimate(usageEstimate, text) {
  const tokens = countTokens(typeof text === "string" ? text : JSON.stringify(text));
  usageEstimate.output_tokens += tokens;
  usageEstimate.total_tokens += tokens;
}

function normalizeServerToolResultBlock(serverToolUse, resultBlock) {
  return {
    type: "server_tool_result",
    name: serverToolUse.name,
    tool_use_id: resultBlock.tool_use_id,
    result_type: resultBlock.type,
    is_error: Boolean(resultBlock.is_error),
    content: clone(resultBlock.content),
    extra: Object.fromEntries(
      Object.entries(resultBlock).filter(
        ([key]) => !["type", "tool_use_id", "is_error", "content"].includes(key),
      ),
    ),
  };
}

function attachmentFallbackSignals(text) {
  const value = typeof text === "string" ? text : "";
  if (!value) {
    return [];
  }

  const patterns = [
    /自动分析超时/,
    /视觉识别.{0,20}超时/,
    /视觉通道.{0,20}(?:坏|挂|不可用|不稳定)/,
    /上游.{0,20}(?:30\s*s|30\s*秒).{0,20}(?:限制|超时|timeout)/i,
    /上游.{0,10}限制/,
    /没拿到图像内容/,
    /没拿到(?:图片|图像|文件)(?:内容|描述)?/,
    /未(?:拿到|获取到)(?:图片|图像|文件)(?:内容|描述)?/,
    /(?:还是|依然|仍然|依旧).{0,20}(?:拿不到|没拿到).{0,20}(?:图像|图片|附件|文件)/,
    /无法(?:查看|看到|读取|分析)(?:这张|该)?(?:图片|图像|附件|文件)/,
    /no image (?:attached|provided|available)/i,
    /image (?:analysis|analy[sz]e) (?:timed out|timeout)/i,
    /can't (?:see|access|view|read) (?:the )?(?:image|attachment|file)/i,
    /cannot (?:see|access|view|read) (?:the )?(?:image|attachment|file)/i,
  ];

  return patterns.filter((pattern) => pattern.test(value));
}

function shouldRetryNativeAttachmentAnswer(parsedBlocks, normalizedRequest) {
  if (!normalizedRequest.attachments?.length) {
    return false;
  }

  const text = parsedBlocks
    .filter((block) => block.type === "text")
    .map((block) => block.text || "")
    .join("\n");

  return attachmentFallbackSignals(text).length > 0;
}

function nativeAttachmentRetryMessage() {
  return {
    role: "user",
    content: [
      {
        type: "text",
        text:
          "The previous answer incorrectly claimed that image or file analysis was unavailable or timed out. The attachment is available in this same Tabbit request as a native reference. Answer the user's request directly from the attached content. Do not mention auxiliary analysis, timeout, OCR, local paths, or retry options.",
      },
    ],
  };
}

const inflightGatewayRuns = new Map();

/// Attachments move out of `messages` during normalisation, so the request key has to hash them
/// too; two different screenshots with the same text must never dedupe or replay into each other.
function attachmentFingerprint(attachments) {
  if (!Array.isArray(attachments) || attachments.length === 0) {
    return "";
  }
  return attachments
    .map((attachment) => {
      const bytes =
        typeof attachment?.bytes === "string" && attachment.bytes
          ? crypto.createHash("sha256").update(attachment.bytes).digest("hex")
          : "";
      return [
        attachment?.filename || "",
        attachment?.mimeType || attachment?.mediaType || "",
        String(attachment?.sizeBytes ?? ""),
        attachment?.sourceUrl || attachment?.url || "",
        bytes,
      ].join(":");
    })
    .join("|");
}

function gatewayRequestKey(normalizedRequest) {
  try {
    const model = cleanText(
      normalizedRequest.requestedModel || normalizedRequest.publicModel || "",
    );
    const fingerprint = [
      model,
      JSON.stringify(normalizedRequest.system || []),
      JSON.stringify(normalizedRequest.tools?.client || []),
      JSON.stringify(normalizedRequest.tools?.server || []),
      JSON.stringify(normalizedRequest.toolChoice ?? null),
      JSON.stringify(normalizedRequest.thinking ?? null),
      String(normalizedRequest.maxOutputTokens ?? ""),
      JSON.stringify(normalizedRequest.messages || []),
      attachmentFingerprint(normalizedRequest.attachments),
    ].join("\u0000");
    return crypto.createHash("sha256").update(fingerprint).digest("hex");
  } catch {
    return "";
  }
}

function cancelledSessionResult(normalizedRequest) {
  return {
    ok: false,
    error: "cancelled",
    detail: "Request cancelled by the client.",
    requestedModelAlias:
      normalizedRequest?.requestedModel || normalizedRequest?.publicModel,
    attemptedModels: [],
    fallbackHappened: false,
  };
}

function abortRace(signal, normalizedRequest) {
  return new Promise((resolve) => {
    if (signal.aborted) {
      resolve(cancelledSessionResult(normalizedRequest));
      return;
    }
    signal.addEventListener(
      "abort",
      () => resolve(cancelledSessionResult(normalizedRequest)),
      { once: true },
    );
  });
}

/// A deduped run outlives any single subscriber: only the last client leaving aborts it.
/// Attachment runs are slower than a client's retry patience, so they finish and cache instead.
function linkClientSignal(signal, entry) {
  if (!signal) {
    return;
  }
  const onAbort = () => {
    entry.abortedClients += 1;
    if (
      !entry.alwaysFinish &&
      entry.abortedClients >= entry.clients &&
      !entry.controller.signal.aborted
    ) {
      entry.controller.abort();
    }
  };
  if (signal.aborted) {
    onAbort();
    return;
  }
  signal.addEventListener("abort", onAbort, { once: true });
}

const completedGatewayRuns = new Map();
const COMPLETED_RUN_TTL_MS = 10 * 60 * 1000;
const COMPLETED_RUN_MAX = 16;

/// Clients time out and retry while a slow UI run is still going; hand them the finished answer.
function rememberCompletedRun(key, result) {
  if (!key || !result || result.error === "cancelled") {
    return;
  }
  completedGatewayRuns.set(key, { at: Date.now(), result });
  for (const [name, entry] of completedGatewayRuns) {
    if (Date.now() - entry.at > COMPLETED_RUN_TTL_MS) {
      completedGatewayRuns.delete(name);
    }
  }
  while (completedGatewayRuns.size > COMPLETED_RUN_MAX) {
    completedGatewayRuns.delete(completedGatewayRuns.keys().next().value);
  }
}

function messageTextForChunks(message) {
  const blocks = Array.isArray(message?.content) ? message.content : [];
  return blocks
    .map((block) => {
      if (!block || typeof block !== "object") {
        return "";
      }
      if (block.type === "text" && typeof block.text === "string") {
        return block.text;
      }
      if (block.type === "tool_result") {
        if (typeof block.content === "string") {
          return block.content;
        }
        if (Array.isArray(block.content)) {
          return block.content
            .filter(
              (inner) =>
                inner?.type === "text" && typeof inner.text === "string",
            )
            .map((inner) => inner.text)
            .join("\n");
        }
      }
      return "";
    })
    .filter(Boolean)
    .join("\n\n");
}

async function sendDeltaChunks(
  deps,
  workingRequest,
  roomId,
  deltaMessages,
  signal,
  keepRoom,
) {
  const text = deltaMessages
    .map((message) => messageTextForChunks(message))
    .join("\n\n");
  if (text.length < 4000) {
    return null;
  }

  const probe = prepareStructuredPrompt({
    ...workingRequest,
    system: systemWithRoomNote(workingRequest.system),
    messages: [
      { role: "user", content: [{ type: "text", text: "x" }] },
    ],
  });
  const overhead = probe.originalChars - 1;
  const chunkChars = TABBIT_PROMPT_MAX_CHARS - overhead - 500;
  if (chunkChars < 2000) {
    return null;
  }

  const total = Math.ceil(text.length / chunkChars);
  if (total < 2) {
    return null;
  }

  for (let index = 0; index < total; index += 1) {
    if (signal?.aborted) {
      return cancelledSessionResult(workingRequest);
    }

    const slice = text.slice(index * chunkChars, (index + 1) * chunkChars);
    const chunkPrompt = prepareStructuredPrompt({
      ...workingRequest,
      system: systemWithRoomNote(workingRequest.system),
      messages: [
        {
          role: "user",
          content: [
            {
              type: "text",
              text: `[Tool output part ${index + 1}/${total}]\n${slice}`,
            },
          ],
        },
      ],
    });
    if (!chunkPrompt.ok) {
      return null;
    }

    const result = await deps.sendPromptToTabbit({
      prompt: chunkPrompt.prompt,
      model: workingRequest.requestedModel,
      attachments: [],
      effort: resolveThinkingEffort(workingRequest.thinking),
      roomId,
      keepRoom,
      signal,
      clientMessageId: uniqueClientMessageId(
        `${roomId}:chunk:${index}:${Date.now()}:${Math.random()}`,
      ),
    });
    if (!result.ok) {
      return result;
    }

    console.log(
      `[tabbit-chunk] sent ${index + 1}/${total} chars=${slice.length}`,
    );
  }

  return { ok: true, total };
}

export async function runGatewaySession(normalizedRequest, deps, options = {}) {
  const signal = options.signal;
  if (signal?.aborted) {
    return cancelledSessionResult(normalizedRequest);
  }

  sweepDeps = deps;
  sessionStats.requests += 1;

  const key = gatewayRequestKey(normalizedRequest);
  // Only a slow agent-sized attachment run replays a finished answer; small requests stay live.
  const cacheable =
    Boolean(normalizedRequest.attachments?.length) &&
    JSON.stringify(normalizedRequest.messages || []).length >= 12_000;
  if (key) {
    const completed = cacheable ? completedGatewayRuns.get(key) : null;
    if (completed && Date.now() - completed.at <= COMPLETED_RUN_TTL_MS) {
      sessionStats.dedupeJoins += 1;
      console.log("[tabbit-dedupe] replayed a finished identical request");
      return completed.result;
    }
    const existing = inflightGatewayRuns.get(key);
    if (existing) {
      existing.clients += 1;
      linkClientSignal(signal, existing);
      sessionStats.dedupeJoins += 1;
      console.log("[tabbit-dedupe] joined an identical in-flight request");
      return signal
        ? Promise.race([existing.promise, abortRace(signal, normalizedRequest)])
        : existing.promise;
    }
  }

  let runOptions = options;
  let dedupeEntry = null;
  if (key) {
    dedupeEntry = {
      clients: 1,
      abortedClients: 0,
      // The upload/UI path outlives a client's retry window; let it finish for the cache.
      alwaysFinish: Boolean(normalizedRequest.attachments?.length),
      controller: new AbortController(),
      promise: null,
    };
    linkClientSignal(signal, dedupeEntry);
    // The shared run listens to its own controller, not to one client's connection.
    runOptions = { ...options, signal: dedupeEntry.controller.signal };
  }

  const conversationKey =
    ROOM_REUSE_ENABLED && !(normalizedRequest.attachments?.length)
      ? conversationRoomKey(normalizedRequest)
      : "";
  const underlying = conversationKey
    ? withConversationLock(conversationKey, () =>
        runSessionInternal(normalizedRequest, deps, runOptions),
      )
    : runSessionInternal(normalizedRequest, deps, runOptions);

  underlying.then(
    (result) => {
      if (cacheable) {
        rememberCompletedRun(key, result);
      }
      if (result?.ok) {
        sessionStats.ok += 1;
      } else if (result?.error === "cancelled") {
        sessionStats.cancelled += 1;
      } else {
        sessionStats.failed += 1;
      }
      if (result?.usageEstimate) {
        sessionStats.inputTokens += result.usageEstimate.input_tokens || 0;
        sessionStats.outputTokens += result.usageEstimate.output_tokens || 0;
      }
    },
    () => {
      sessionStats.failed += 1;
    },
  );

  if (key) {
    dedupeEntry.promise = underlying;
    inflightGatewayRuns.set(key, dedupeEntry);
    const cleanup = () => {
      if (inflightGatewayRuns.get(key) === dedupeEntry) {
        inflightGatewayRuns.delete(key);
      }
    };
    underlying.then(cleanup, cleanup);
  }

  if (signal) {
    return Promise.race([underlying, abortRace(signal, normalizedRequest)]);
  }
  return underlying;
}

async function runSessionInternal(normalizedRequest, deps, options = {}) {
  const signal = options.signal;
  const workingRequest = clone(normalizedRequest);
  const workingMessages = clone(normalizedRequest.messages);
  const transcriptBlocks = [];
  const usageEstimate = {
    input_tokens: 0,
    output_tokens: 0,
    total_tokens: 0,
    server_tool_use: {
      web_search_requests: 0,
      web_fetch_requests: 0,
      code_execution_requests: 0,
    },
  };

  let fileContentRetries = 0;

  const roomReuseEnabled =
    ROOM_REUSE_ENABLED &&
    !(workingRequest.attachments?.length) &&
    typeof deps.sendPromptToTabbit === "function";
  const roomKey = roomReuseEnabled ? conversationRoomKey(workingRequest) : "";
  const currentToolsSignature = toolsSignature(workingRequest);
  let roomSession = null;

  if (roomKey) {
    trimRoomSessions(deps);
    roomSession = roomSessions.get(roomKey) || null;
    const roomTooLarge =
      roomSession &&
      Number(roomSession.sentChars || 0) >= ROOM_MAX_CONTEXT_CHARS;
    if (
      roomSession &&
      (roomSession.toolsSignature !== currentToolsSignature || roomTooLarge)
    ) {
      console.log(
        `[tabbit-room] rotating room=${roomSession.roomId?.slice(0, 8)} chars=${Number(roomSession.sentChars || 0)} reason=${roomTooLarge ? "context" : "tools"}`,
      );
      roomSessions.delete(roomKey);
      scheduleRoomStateSave();
      if (roomSession.roomId && deps.deleteRoom) {
        void deps.deleteRoom(roomSession.roomId);
      }
      roomSession = null;
    }
  }

  for (let iteration = 0; iteration < 8; iteration += 1) {
    if (signal?.aborted) {
      return cancelledSessionResult(workingRequest);
    }

    const currentHashes = messageHashes(workingMessages);
    const clientMessageId = uniqueClientMessageId(
      `${roomKey || "noroom"}\u0000${currentHashes.join(",")}\u0000${iteration}\u0000${Date.now()}\u0000${Math.random()}`,
    );
    let reusedRoomId = "";
    let reusedDeltaCount = 0;
    let preparedPrompt = null;

    if (
      roomSession?.roomId &&
      hashesMatchPrefix(roomSession.sentHashes, currentHashes) &&
      currentHashes.length > roomSession.sentHashes.length
    ) {
      const deltaMessages = matchableMessages(workingMessages).slice(
        roomSession.sentHashes.length,
      );
      const deltaPrompt = prepareStructuredPrompt({
        ...workingRequest,
        system: systemWithRoomNote(workingRequest.system),
        messages: deltaMessages,
      });
      if (deltaPrompt.ok && !deltaPrompt.compacted) {
        preparedPrompt = deltaPrompt;
        reusedRoomId = roomSession.roomId;
        reusedDeltaCount = deltaMessages.length;
      } else {
        const chunkStatus = await sendDeltaChunks(
          deps,
          workingRequest,
          roomSession.roomId,
          deltaMessages,
          signal,
          roomReuseEnabled,
        );
        if (chunkStatus && chunkStatus.ok === false) {
          return chunkStatus;
        }
        if (chunkStatus?.ok) {
          const notePrompt = prepareStructuredPrompt({
            ...workingRequest,
            system: systemWithRoomNote(workingRequest.system),
            messages: [
              {
                role: "user",
                content: [
                  {
                    type: "text",
                    text: `The latest tool output was delivered in ${chunkStatus.total} parts above. Use it and reply with exactly one JSON envelope now.`,
                  },
                ],
              },
            ],
          });
          if (notePrompt.ok) {
            preparedPrompt = notePrompt;
            reusedRoomId = roomSession.roomId;
            reusedDeltaCount = 0;
          }
        }
      }
    }

    if (!preparedPrompt) {
      preparedPrompt = prepareStructuredPrompt({
        ...workingRequest,
        messages: workingMessages,
      });
    }

    if (reusedRoomId) {
      console.log(
        `[tabbit-room] append room=${reusedRoomId.slice(0, 8)} delta_msgs=${reusedDeltaCount} sent=${preparedPrompt.sentChars} original=${preparedPrompt.originalChars}`,
      );
    } else if (preparedPrompt.compacted) {
      console.log(
        `[tabbit-prompt] original=${preparedPrompt.originalChars} sent=${preparedPrompt.sentChars} compacted=true level=${preparedPrompt.compactionLevel || 0} omitted_messages=${preparedPrompt.omittedMessageCount}`,
      );
    }

    if (!preparedPrompt.ok) {
      return {
        ok: false,
        error: "prompt_too_large",
        detail: `Structured prompt is ${preparedPrompt.sentChars} characters after safe compaction, exceeding the ${preparedPrompt.limitChars || TABBIT_PROMPT_MAX_CHARS}-character budget. Reduce the current user input, attachment metadata, tool schemas, or recent conversation context.`,
        requestedModelAlias: workingRequest.requestedModel,
        attemptedModels: [],
        fallbackHappened: false,
        promptCompaction: {
          originalChars: preparedPrompt.originalChars,
          sentChars: preparedPrompt.sentChars,
          compacted: preparedPrompt.compacted,
          omittedMessageCount: preparedPrompt.omittedMessageCount,
        },
      };
    }

    const prompt = preparedPrompt.prompt;
    addTokenEstimate(usageEstimate, prompt);

    const tabbitResult = await deps.sendPromptToTabbit({
      prompt,
      model: workingRequest.requestedModel,
      attachments: workingRequest.attachments || [],
      effort: resolveThinkingEffort(workingRequest.thinking),
      signal,
      clientMessageId,
      ...(reusedRoomId ? { roomId: reusedRoomId } : {}),
      ...(roomReuseEnabled ? { keepRoom: true } : {}),
    });

    if (!tabbitResult.ok) {
      return tabbitResult;
    }

    if (roomReuseEnabled && roomKey) {
      const activeRoomId = reusedRoomId || cleanText(tabbitResult.roomId);
      if (activeRoomId) {
        roomSession = {
          roomId: activeRoomId,
          sentHashes: currentHashes,
          sentChars:
            (reusedRoomId ? Number(roomSession?.sentChars || 0) : 0) +
            preparedPrompt.sentChars,
          toolsSignature: currentToolsSignature,
          updatedAt: Date.now(),
        };
        roomSessions.set(roomKey, roomSession);
        scheduleRoomStateSave();
        trimRoomSessions(deps);
      }
    }

    const tabbitText = repairTextEncoding(tabbitResult.text || "");
    addOutputTokenEstimate(usageEstimate, tabbitText);

    let parsed;
    try {
      parsed = parseStructuredEnvelope(tabbitText);
    } catch (parseError) {
      const directConversion = synthesizeToolCallFromText(
        tabbitText,
        workingRequest,
      );
      if (directConversion) {
        parsed = directConversion;
      } else if (
        !tabbitText.includes("{") &&
        shouldRequestFileContent(workingRequest, tabbitText) &&
        fileContentRetries < 2
      ) {
        // The model refused the JSON envelope in plain prose; skip the repair
        // round trip and ask for the full file content directly.
        fileContentRetries += 1;
        workingMessages.push({
          role: "assistant",
          content: [
            {
              type: "text",
              text: cleanText(tabbitText) || "(no content)",
            },
          ],
        });
        workingMessages.push(fileContentRetryMessage());
        continue;
      } else if (tabbitText.length > Math.min(12000, TABBIT_PROMPT_MAX_CHARS - 1500)) {
        const fallbackText = cleanText(tabbitText);
        if (fallbackText) {
          return {
            ok: true,
            contentBlocks: [{ type: "text", text: fallbackText }],
            stopReason: "end_turn",
            selectedModel: tabbitResult.gatewayModelId,
            attemptedModels: tabbitResult.attemptedModels || [],
            fallbackHappened: Boolean(tabbitResult.fallbackHappened),
            ...(tabbitResult.source ? { source: tabbitResult.source } : {}),
            ...(tabbitResult.remappedFrom
              ? { remappedFrom: tabbitResult.remappedFrom }
              : {}),
            usageEstimate,
            rawText: tabbitText,
          };
        }
        return {
          ok: false,
          error: "invalid_request",
          detail:
            parseError instanceof Error
              ? parseError.message
              : "The Tabbit reply could not be converted into a structured response.",
        };
      } else {
        const repaired = await repairStructuredEnvelope(
          tabbitText,
          workingRequest,
          deps,
          workingRequest.requestedModel,
          signal,
        );

        if (!repaired.ok) {
          return repaired;
        }

        const repairedText = repairTextEncoding(repaired.text || "");
        try {
          parsed = parseStructuredEnvelope(repairedText);
        } catch {
          const repairedConversion =
            synthesizeToolCallFromText(repairedText, workingRequest) ||
            synthesizeToolCallFromText(tabbitText, workingRequest);
          if (repairedConversion) {
            parsed = repairedConversion;
          } else if (
            hasFileIntent(workingRequest, tabbitText) &&
            findFileWriteTool(workingRequest) &&
            fileContentRetries < 2
          ) {
            fileContentRetries += 1;
            workingMessages.push({
              role: "assistant",
              content: [
                {
                  type: "text",
                  text: cleanText(tabbitText) || cleanText(repairedText) || "(no content)",
                },
              ],
            });
            workingMessages.push(fileContentRetryMessage());
            continue;
          } else {
            const fallbackText =
              cleanText(tabbitText) || cleanText(repairedText);
            if (fallbackText) {
              return {
                ok: true,
                contentBlocks: [{ type: "text", text: fallbackText }],
                stopReason: "end_turn",
                selectedModel: tabbitResult.gatewayModelId,
                attemptedModels: tabbitResult.attemptedModels || [],
                fallbackHappened: Boolean(tabbitResult.fallbackHappened),
                ...(tabbitResult.source ? { source: tabbitResult.source } : {}),
                ...(tabbitResult.remappedFrom
                  ? { remappedFrom: tabbitResult.remappedFrom }
                  : {}),
                usageEstimate,
                rawText: tabbitText,
              };
            }

            return {
              ok: false,
              error: "invalid_request",
              detail:
                parseError instanceof Error
                  ? parseError.message
                  : "The Tabbit reply could not be converted into a structured response.",
            };
          }
        }
      }
    }

    const parsedText = contentBlocksToText(parsed.contentBlocks);
    const hasParsedToolUse = parsed.contentBlocks.some(
      (block) => block.type === "tool_use" || block.type === "server_tool_use",
    );

    if (!hasParsedToolUse) {
      const textConversion = synthesizeToolCallFromText(
        parsedText,
        workingRequest,
      );
      if (textConversion) {
        parsed = textConversion;
      } else if (
        shouldRequestFileContent(workingRequest, parsedText) &&
        fileContentRetries < 2
      ) {
        fileContentRetries += 1;
        workingMessages.push({
          role: "assistant",
          content: clone(parsed.contentBlocks),
        });
        workingMessages.push(fileContentRetryMessage());
        continue;
      }
    }

    const hasServerTool = parsed.contentBlocks.some(
      (block) => block.type === "server_tool_use",
    );
    const hasClientTool = parsed.contentBlocks.some(
      (block) => block.type === "tool_use",
    );

    const unavailableTools = unavailableClientToolUses(
      parsed.contentBlocks,
      workingRequest,
    );
    if (unavailableTools.length) {
      workingMessages.push({
        role: "assistant",
        content: clone(parsed.contentBlocks),
      });
      workingMessages.push({
        role: "user",
        content: [
          {
            type: "tool_result",
            tool_use_id: unavailableTools[0].id,
            is_error: true,
            content: [
              {
                type: "text",
                text:
                  `The client tool '${unavailableTools[0].name}' is unavailable for this turn because the image or file is already attached as a native Tabbit reference. Answer directly from the attached Tabbit reference instead. Return end_turn text only.`,
              },
            ],
          },
        ],
      });
      continue;
    }

    if (shouldRetryNativeAttachmentAnswer(parsed.contentBlocks, workingRequest)) {
      workingMessages.push({
        role: "assistant",
        content: clone(parsed.contentBlocks),
      });
      workingMessages.push(nativeAttachmentRetryMessage());
      continue;
    }

    try {
      validateSelectedTools(parsed.contentBlocks, workingRequest);
    } catch (error) {
      const invalidTool = parsed.contentBlocks.find(
        (block) =>
          (block.type === "tool_use" || block.type === "server_tool_use") &&
          !activeClientTools(workingRequest).some(
            (tool) => tool.name === block.name,
          ) &&
          !workingRequest.tools.server.some((tool) => tool.name === block.name),
      );
      if (invalidTool) {
        const available = [
          ...activeClientTools(workingRequest).map((tool) => tool.name),
          ...workingRequest.tools.server.map((tool) => tool.name),
        ];
        workingMessages.push({
          role: "assistant",
          content: clone(parsed.contentBlocks),
        });
        workingMessages.push({
          role: "user",
          content: [
            {
              type: "tool_result",
              tool_use_id: invalidTool.id,
              is_error: true,
              content: [
                {
                  type: "text",
                  text: `Tool '${invalidTool.name}' is not available in this turn. Available tools: ${
                    available.length ? available.join(", ") : "(none)"
                  }. Return exactly one JSON envelope using only the available tools.`,
                },
              ],
            },
          ],
        });
        continue;
      }
      return {
        ok: false,
        error: "invalid_request",
        detail: error instanceof Error ? error.message : String(error),
      };
    }

    if (hasServerTool && hasClientTool) {
      return {
        ok: false,
        error: "invalid_request",
        detail: "Structured response mixed client tool_use and server_tool_use blocks.",
      };
    }

    transcriptBlocks.push(...clone(parsed.contentBlocks));
    workingMessages.push({
      role: "assistant",
      content: clone(parsed.contentBlocks),
    });

    if (!hasServerTool) {
      return {
        ok: true,
        contentBlocks: transcriptBlocks,
        stopReason: parsed.stopReason,
        selectedModel: tabbitResult.gatewayModelId,
        attemptedModels: tabbitResult.attemptedModels || [],
        fallbackHappened: Boolean(tabbitResult.fallbackHappened),
        ...(tabbitResult.source ? { source: tabbitResult.source } : {}),
        ...(tabbitResult.remappedFrom
          ? { remappedFrom: tabbitResult.remappedFrom }
          : {}),
        usageEstimate,
        rawText: tabbitText,
      };
    }

    const serverResults = [];
    for (const block of parsed.contentBlocks.filter(
      (entry) => entry.type === "server_tool_use",
    )) {
      incrementUsage(usageEstimate, block);
      const resultBlock = await deps.executeServerToolUse(block);
      const normalizedResult = normalizeServerToolResultBlock(block, resultBlock);
      transcriptBlocks.push(normalizedResult);
      serverResults.push(normalizedResult);
    }

    workingMessages.push({
      role: "user",
      content: serverResults,
    });
  }

  return {
    ok: false,
    error: "invalid_request",
    detail: "Exceeded the server tool loop limit of 8 iterations.",
  };
}
