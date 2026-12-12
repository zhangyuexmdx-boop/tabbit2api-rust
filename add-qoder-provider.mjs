import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import crypto from "node:crypto";

const settingsPath = path.join(os.homedir(), ".qoder", "settings.json");
const settings = JSON.parse(fs.readFileSync(settingsPath, "utf8"));
settings.providers = settings.providers || {};

const providerId = `qoder-custom-${crypto.randomUUID()}`;
const base = {
  contextWindow: 32768,
  maxOutputTokens: 8192,
  capabilities: { vision: false },
};
const modelIds = [
  ["tabbit/GLM-5.4", "Tabbit GLM-5.4"],
  ["tabbit/Kimi-K3", "Tabbit Kimi-K3"],
  ["tabbit/DeepSeek-V4-Pro", "Tabbit DeepSeek-V4-Pro"],
  ["tabbit/Qwen4-Max", "Tabbit Qwen4-Max"],
  ["tabbit/Doubao-Seed-2.1-Pro", "Tabbit Doubao-2.1-Pro"],
  ["tabbit/Default", "Tabbit Default"],
];

settings.providers[providerId] = {
  baseUrl: "http://127.0.0.1:50124/v1",
  apiKey: process.env.TABBIT_API_KEY || "sk-tabbit-local",
  type: "openai-compatible",
  protocol: "openai",
  authType: "bearer",
  model: "tabbit/GLM-5.4",
  models: modelIds.map(([model, displayName]) => ({
    model,
    displayName,
    ...base,
  })),
};

fs.writeFileSync(settingsPath, JSON.stringify(settings, null, 2));
console.log(providerId);
