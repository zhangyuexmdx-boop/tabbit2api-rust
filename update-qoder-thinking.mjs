import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const settingsPath = path.join(os.homedir(), ".qoder", "settings.json");
const settings = JSON.parse(fs.readFileSync(settingsPath, "utf8"));
const provider = settings.providers["qoder-custom-183cab1d-6b43-445e-9bc8-dca49010dcac"];
if (!provider) throw new Error("Tabbit provider not found");

const levels = {
  "tabbit/GLM-5.3-Flash": ["low", "high", "max"],
  "tabbit/MiniMax-M4": ["low", "medium", "high", "xhigh", "max"],
};

for (const model of provider.models) {
  model.capabilities = {
    vision: false,
    thinking: {
      modes: ["enabled"],
      supportsEffort: true,
      supportedEffortLevels: levels[model.model] || [],
    },
  };
}

fs.writeFileSync(settingsPath, JSON.stringify(settings, null, 2));
console.log(
  provider.models
    .map((m) => `${m.model}: ${m.capabilities.thinking.supportedEffortLevels.join("/")}`)
    .join("\n"),
);
