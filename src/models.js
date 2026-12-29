// >>> rust-anything: models-rs is on. `rust-anything disable ../rust/models-rs` removes this block.
// @ts-ignore
const __rustAnything_models_rs = ((p) => p && p.env.RUST_ANYTHING_MODE !== 'old' && p.env.RUST_ANYTHING_UNIT_MODELS !== 'original' && (() => { try { const m = p.getBuiltinModule('node:module'); const at = p.getBuiltinModule('node:path').join(import.meta.dirname, "../rust/models-rs/index.cjs"); return m.createRequire(at)(at) } catch (e) { if (p.env.RUST_ANYTHING_MODE === 'new') throw e } })())(globalThis.process)
// @ts-ignore
if (__rustAnything_models_rs) { resolveAnthropicModelAlias = __rustAnything_models_rs.resolveAnthropicModelAlias; normalizeAnthropicRequestedModel = __rustAnything_models_rs.normalizeAnthropicRequestedModel; mapGatewayModelsToOpenAi = __rustAnything_models_rs.mapGatewayModelsToOpenAi; mapGatewayModelsToAnthropic = __rustAnything_models_rs.mapGatewayModelsToAnthropic; getAnthropicModelById = __rustAnything_models_rs.getAnthropicModelById }
// <<< rust-anything: models-rs
const PRIORITY_ALIAS = {
  id: "tabbit/priority",
  displayName: "Tabbit Priority",
  gatewayModelId: "tabbit/priority",
};

const ANTHROPIC_MODEL_ALIASES = [PRIORITY_ALIAS];

const ANTHROPIC_ALIAS_BY_ID = new Map(
  ANTHROPIC_MODEL_ALIASES.map((entry) => [entry.id, entry]),
);

function cleanModelText(value) {
  return typeof value === "string" ? value.trim() : "";
}

function defaultAnthropicGatewayModel() {
  const configured = cleanModelText(process.env.TABBIT_ANTHROPIC_DEFAULT_MODEL);
  if (!configured) {
    return PRIORITY_ALIAS.gatewayModelId;
  }
  return /^tabbit\//i.test(configured)
    ? `tabbit/${configured.slice("tabbit/".length)}`
    : `tabbit/${configured}`;
}

export function resolveAnthropicModelAlias(model) {
  const trimmed = cleanModelText(model);
  if (!trimmed) {
    return null;
  }

  const lowered = trimmed.toLowerCase();
  if (lowered === PRIORITY_ALIAS.id || lowered === "priority") {
    return ANTHROPIC_ALIAS_BY_ID.get(PRIORITY_ALIAS.id) || PRIORITY_ALIAS;
  }

  // Any explicit Tabbit model id (`tabbit/Default`, `tabbit/GLM-5.3-Flash`, ...) is valid on
  // the Anthropic route too, so Claude Code / OpenClaw can pick a concrete model.
  const tabbitMatch = trimmed.match(/^tabbit\/(.+)$/i);
  if (tabbitMatch && tabbitMatch[1].trim()) {
    const suffix = tabbitMatch[1].trim();
    const id = `tabbit/${suffix}`;
    return { id, displayName: suffix, gatewayModelId: id };
  }

  // Claude Code and other Anthropic clients hardcode Claude model names. Map them to the
  // configured default (priority chain unless TABBIT_ANTHROPIC_DEFAULT_MODEL overrides it).
  if (/^(?:claude(?:[-_.]|$)|anthropic[./])/i.test(trimmed)) {
    return {
      id: trimmed,
      displayName: trimmed,
      gatewayModelId: defaultAnthropicGatewayModel(),
    };
  }

  return null;
}

export function normalizeAnthropicRequestedModel(model) {
  const alias = resolveAnthropicModelAlias(model);
  return alias ? alias.gatewayModelId : model;
}

function anthropicModelFromAlias(alias) {
  return {
    type: "model",
    id: alias.id,
    display_name: alias.displayName,
    created_at: "2025-01-01T00:00:00Z",
  };
}

export function mapGatewayModelsToOpenAi(models) {
  return {
    object: "list",
    data: models.map((model) => ({
      id: model.id,
      object: "model",
      created: 0,
      owned_by: "tabbit",
      tabbit_display_name: model.tabbit_display_name || model.displayName,
      tabbit_selected_model: model.selectedModel || null,
      supports_images: Boolean(model.supports_images),
      supports_tools: Boolean(model.supports_tools),
      support_thinking: Boolean(model.support_thinking),
      model_access_type: model.model_access_type || null,
      priority_group: model.priority_group || null,
      priority_rank: model.priority_rank || null,
      available_in_tabbit_catalog: Boolean(model.available_in_tabbit_catalog),
    })),
  };
}

export function mapGatewayModelsToAnthropic(models) {
  const data = ANTHROPIC_MODEL_ALIASES.map(anthropicModelFromAlias);
  const seen = new Set(data.map((entry) => entry.id));
  for (const model of Array.isArray(models) ? models : []) {
    const id = cleanModelText(model?.id);
    if (!id || seen.has(id)) {
      continue;
    }
    seen.add(id);
    data.push({
      type: "model",
      id,
      display_name:
        cleanModelText(model.tabbit_display_name) ||
        cleanModelText(model.displayName) ||
        id,
      created_at: "2025-01-01T00:00:00Z",
    });
  }
  return {
    data,
    has_more: false,
    first_id: data[0]?.id || null,
    last_id: data[data.length - 1]?.id || null,
  };
}

export function getAnthropicModelById(modelId) {
  const alias = resolveAnthropicModelAlias(modelId);
  return alias ? anthropicModelFromAlias(alias) : null;
}
