#!/usr/bin/env node
import fs from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";

const GATEWAY = "http://127.0.0.1:50124/v1";
const FMODEL = "http://127.0.0.1:3425/v1";

// 能力字段（efforts / defaultEffort / contextWindow）来自 Tabbit 原始模型目录
// /__rust/raw-models 的 thinking.levels 与上下文说明（2026-12-24 实测）。
const MODELS = [
  {
    id: "Default",
    displayName: "Tabbit Default · 默认无限模型",
    access: "free_unlimited",
    effort: ["low", "medium", "high"],
    efforts: [],
    defaultEffort: "low",
  },
  {
    id: "GLM-5.3-Flash",
    displayName: "Tabbit GLM-5.3-Flash · 计量额度",
    access: "free_metered",
    effort: ["low", "medium", "high"],
    efforts: ["low", "high", "max"],
    defaultEffort: "low",
    contextWindow: 1000000,
  },
  {
    id: "MiniMax-M4",
    displayName: "Tabbit MiniMax-M4 · 高级额度",
    access: "premium_only",
    effort: ["low", "medium", "high"],
    efforts: ["low", "medium", "high", "xhigh", "max"],
    defaultEffort: "low",
    contextWindow: 1000000,
  },
  {
    id: "DeepSeek-V4.1-Flash-1214",
    displayName: "Tabbit DeepSeek-V4.1-Flash-1214 · 计量新模型",
    access: "free_metered",
    effort: ["low", "high", "max"],
    efforts: ["low", "high", "max"],
    defaultEffort: "low",
    contextWindow: 1000000,
  },
  {
    id: "Kimi-K3.2-Flash",
    displayName: "Tabbit Kimi-K3.2-Flash · 计量额度",
    access: "free_metered",
    effort: ["low", "medium", "high", "xhigh", "max"],
    efforts: ["low", "medium", "high", "xhigh", "max"],
    defaultEffort: "medium",
    contextWindow: 1000000,
  },
];

export function tabbitFmodelProvider() {
  return {
    id: "tabbit",
    kind: "openai",
    base_url: GATEWAY,
    quota_url: `${GATEWAY}/quotas`,
    note:
      "本机 Tabbit Browser 订阅账号。额度来自 tabbit2api 的脱敏订阅周期接口；仅显式选择 tabbit/* 时使用，不进入任何自动路由池。",
    tags: ["tabbit", "manual", "subscription"],
    policy: {
      mode: "allowlist",
      allow_models: MODELS.map((model) => model.id),
      note:
        "默认、计量与高级模型均须由用户在 Fmodel/Qoder 中显式选择；不自动跨模型切换。",
    },
    models: MODELS.map((model) => ({
      id: model.id,
      upstream: `tabbit/${model.id}`,
      ...(model.contextWindow ? { context_window: model.contextWindow } : {}),
      efforts: model.efforts,
      default_effort: model.defaultEffort,
    })),
    accounts: [
      {
        id: "tabbit-web",
        label: "Tabbit Browser · 本机订阅",
        api_key: "sk-tabbit-local",
        weight: 1,
        tags: ["tabbit"],
        note:
          "登录态由 tabbit2api 在本机同步；Fmodel 不保存第三方账号密码或浏览器令牌。",
      },
    ],
  };
}

export function registerFmodelProvider(pool) {
  if (!pool || !Array.isArray(pool.providers)) {
    throw new Error("Fmodel API pool has no providers array.");
  }
  const provider = tabbitFmodelProvider();
  const index = pool.providers.findIndex((row) => row?.id === provider.id);
  if (index === -1) {
    pool.providers.push(provider);
  } else {
    pool.providers[index] = provider;
  }
  return pool;
}

function qoderModel(model) {
  return {
    model: `tabbit/${model.id}`,
    displayName: model.displayName,
    contextWindow: model.contextWindow || 262144,
    maxOutputTokens: 32768,
    capabilities: {
      vision: true,
      thinking: {
        modes: ["enabled"],
        supportsEffort: true,
        supportedEffortLevels: [...(model.effort ?? ["low", "medium", "high"])],
      },
    },
    features: {
      capabilities: {
        vision: true,
      },
    },
  };
}

export function registerQoderModels(settings) {
  if (!settings?.providers || typeof settings.providers !== "object") {
    throw new Error("Qoder settings have no providers object.");
  }
  let matched = 0;
  for (const provider of Object.values(settings.providers)) {
    if (!provider || provider.baseUrl !== FMODEL) {
      continue;
    }
    matched += 1;
    if (!Array.isArray(provider.models)) {
      provider.models = [];
    }
    for (const model of MODELS) {
      const row = qoderModel(model);
      const index = provider.models.findIndex(
        (existing) => existing?.model === row.model,
      );
      if (index === -1) {
        provider.models.push(row);
      } else {
        provider.models[index] = row;
      }
    }
  }
  if (!matched) {
    throw new Error(`Qoder has no provider pointing at ${FMODEL}.`);
  }
  return settings;
}

async function readJson(file) {
  return JSON.parse(await fs.readFile(file, "utf8"));
}

async function updateJson(file, update, { dryRun = false } = {}) {
  const before = await fs.readFile(file, "utf8");
  const value = JSON.parse(before);
  update(value);
  const after = `${JSON.stringify(value, null, 2)}\n`;
  if (after === before) {
    return { file, changed: false };
  }
  if (dryRun) {
    return { file, changed: true, dryRun: true };
  }

  const stamp = new Date().toISOString().replace(/[-:.TZ]/g, "");
  const backup = `${file}.bak-pre-tabbit-${stamp}`;
  await fs.copyFile(file, backup, fs.constants.COPYFILE_EXCL);
  const temporary = `${file}.tmp-tabbit-${process.pid}`;
  await fs.writeFile(temporary, after, "utf8");
  await fs.rename(temporary, file);
  return { file, changed: true, backup };
}

function parseArgs(argv) {
  const home = os.homedir();
  const options = {
    apiPool: path.join(
      home,
      ".dshf-l4",
      "plugins",
      "quota-gateway",
      "api-pool.json",
    ),
    qoderSettings: path.join(home, ".qoder-cn", "settings.json"),
    qoder: true,
    dryRun: false,
  };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === "--api-pool") {
      options.apiPool = path.resolve(argv[++index]);
    } else if (arg === "--qoder-settings") {
      options.qoderSettings = path.resolve(argv[++index]);
    } else if (arg === "--no-qoder") {
      options.qoder = false;
    } else if (arg === "--dry-run") {
      options.dryRun = true;
    } else {
      throw new Error(`Unknown argument: ${arg}`);
    }
  }
  return options;
}

export async function main(argv = process.argv.slice(2)) {
  const options = parseArgs(argv);
  const results = [];
  results.push(
    await updateJson(
      options.apiPool,
      registerFmodelProvider,
      { dryRun: options.dryRun },
    ),
  );
  if (options.qoder) {
    results.push(
      await updateJson(
        options.qoderSettings,
        registerQoderModels,
        { dryRun: options.dryRun },
      ),
    );
  }
  console.log(
    JSON.stringify({
      ok: true,
      provider: "tabbit",
      models: MODELS.map((model) => `tabbit/${model.id}`),
      results: results.map((result) => ({
        target:
          result.file === options.apiPool ? "fmodel-api-pool" : "qoder-settings",
        changed: result.changed,
        backup: result.backup ? path.basename(result.backup) : null,
        dryRun: Boolean(result.dryRun),
      })),
    }),
  );
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  main().catch((error) => {
    console.error(error instanceof Error ? error.message : String(error));
    process.exitCode = 1;
  });
}
