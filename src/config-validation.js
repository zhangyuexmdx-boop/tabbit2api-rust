const NUMERIC_BOUNDS = {
  TABBIT_RPM_START: [1, 120],
  TABBIT_RPM_MIN: [1, 60],
  TABBIT_RPM_MAX: [1, 120],
  TABBIT_RPM_BURST: [1, 20],
  TABBIT_RATE_LIMIT_RETRIES: [0, 10],
  TABBIT_PROMPT_TARGET_CHARS: [1000, 60000],
  TABBIT_PROMPT_MAX_CHARS: [1000, 60000],
  TABBIT_ATTACHMENT_PROMPT_TARGET_CHARS: [500, 60000],
  TABBIT_ATTACHMENT_PROMPT_MAX_CHARS: [500, 60000],
  TABBIT_CONTEXT_SECTION_CHARS: [500, 60000],
  TABBIT_RECENT_MESSAGE_COUNT: [1, 100],
  TABBIT_ROOM_SESSIONS: [1, 200],
  TABBIT_SEND_TIMEOUT_MS: [1000, 3_600_000],
  TABBIT_DIRECT_RETRY_MS: [1000, 3_600_000],
  TABBIT_ROOM_TTL_MS: [60_000, 7 * 24 * 60 * 60_000],
  TABBIT_ROOM_SWEEP_MS: [10_000, 24 * 60 * 60_000],
};

export function validateGatewayConfig(env = process.env) {
  const warnings = [];

  for (const [name, [min, max]] of Object.entries(NUMERIC_BOUNDS)) {
    const raw = env[name];
    if (raw === undefined || raw === "") {
      continue;
    }
    const value = Number(raw);
    if (!Number.isFinite(value) || value < min || value > max) {
      warnings.push(`${name}=${raw} is invalid (expected ${min}-${max})`);
    }
  }

  const rpmMin = Number(env.TABBIT_RPM_MIN || 1);
  const rpmMax = Number(env.TABBIT_RPM_MAX || 20);
  const rpmStart = Number(env.TABBIT_RPM_START || 6);
  if (rpmMin > rpmMax) {
    warnings.push("TABBIT_RPM_MIN is greater than TABBIT_RPM_MAX");
  }
  if (rpmStart < rpmMin || rpmStart > rpmMax) {
    warnings.push("TABBIT_RPM_START is outside TABBIT_RPM_MIN..TABBIT_RPM_MAX");
  }

  const target = Number(env.TABBIT_PROMPT_TARGET_CHARS || 20_000);
  const max = Number(env.TABBIT_PROMPT_MAX_CHARS || 20_500);
  if (target > max) {
    warnings.push(
      "TABBIT_PROMPT_TARGET_CHARS should not exceed TABBIT_PROMPT_MAX_CHARS",
    );
  }
  if (max > 21_000) {
    warnings.push(
      "TABBIT_PROMPT_MAX_CHARS is above Tabbit's observed ~20500-character limit",
    );
  }

  const attachmentTarget = Number(
    env.TABBIT_ATTACHMENT_PROMPT_TARGET_CHARS || 6_000,
  );
  const attachmentMax = Number(env.TABBIT_ATTACHMENT_PROMPT_MAX_CHARS || 8_000);
  if (attachmentTarget > attachmentMax) {
    warnings.push(
      "TABBIT_ATTACHMENT_PROMPT_TARGET_CHARS should not exceed TABBIT_ATTACHMENT_PROMPT_MAX_CHARS",
    );
  }

  if (String(env.TABBIT_ROUTE_FALLBACK ?? "0") !== "0") {
    warnings.push(
      "TABBIT_ROUTE_FALLBACK is enabled; requests may switch models, which conflicts with the single-model policy",
    );
  }

  return warnings;
}
