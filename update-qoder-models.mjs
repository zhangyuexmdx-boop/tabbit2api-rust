import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const settingsPath = path.join(os.homedir(), ".qoder", "settings.json");
const settings = JSON.parse(fs.readFileSync(settingsPath, "utf8"));
const target = Object.entries(settings.providers || {}).find(([, value]) =>
  typeof value?.baseUrl === "string" &&
  value.baseUrl.startsWith("http://127.0.0.1:50124"),
);

if (!target) {
  throw new Error("No Qoder provider pointing at http://127.0.0.1:50124/v1.");
}

const [providerId, provider] = target;
const effort = (levels) => ({
  modes: ["enabled"],
  supportsEffort: true,
  supportedEffortLevels: levels,
});
const noThinking = { modes: [], supportsEffort: false, supportedEffortLevels: [] };

provider.models = [
  {
    model: "tabbit/GLM-5.3-Flash",
    displayName: "Tabbit GLM-5.3-Flash",
    contextWindow: 262144,
    maxOutputTokens: 8192,
    capabilities: { vision: true, thinking: effort(["low", "high", "max"]) },
  },
  {
    model: "tabbit/MiniMax-M4",
    displayName: "Tabbit MiniMax-M4（1M·高级额度）",
    contextWindow: 262144,
    maxOutputTokens: 8192,
    capabilities: {
      vision: true,
      thinking: effort(["low", "medium", "high", "xhigh", "max"]),
    },
  },
  {
    model: "tabbit/Default",
    displayName: "Tabbit 免费默认",
    contextWindow: 262144,
    maxOutputTokens: 8192,
    capabilities: { vision: true, thinking: noThinking },
  },
];

provider.model = "tabbit/GLM-5.3-Flash";
settings.providers[providerId] = provider;
fs.writeFileSync(settingsPath, JSON.stringify(settings, null, 2));
console.log(`provider: ${providerId}`);
console.log(
  `models: ${provider.models.map((model) => `${model.model}=${model.contextWindow}`).join(", ")}`,
);
console.log(`default: ${provider.model}`);
