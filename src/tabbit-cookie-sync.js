import fs from "node:fs";
import path from "node:path";
import { spawnSync } from "node:child_process";

const TASK_NAME = "dshf-tabbit2api-session-sync";
const COOKIE_PROGRAM = `
const rows = await context.cookies("https://web.tabbit.com");
return rows.map((cookie) => ({
  name: cookie.name,
  value: cookie.value,
  domain: cookie.domain,
  path: cookie.path,
  expires: cookie.expires,
  httpOnly: cookie.httpOnly,
  secure: cookie.secure,
  sameSite: cookie.sameSite
}));
`;

export function localAgentCliPath(env = process.env, platform = process.platform) {
  if (env.TABBIT_LOCAL_AGENT_CLI) {
    return env.TABBIT_LOCAL_AGENT_CLI;
  }
  if (platform !== "win32" || !env.LOCALAPPDATA) {
    return "";
  }
  return path.win32.join(
    env.LOCALAPPDATA,
    "Tabbit",
    "LocalAgent",
    "bin",
    "tabbit-cli.exe",
  );
}

function normalizedCookies(value) {
  if (!Array.isArray(value)) {
    throw new Error("LocalAgent returned no cookie list.");
  }
  const rows = [];
  for (const cookie of value.slice(0, 64)) {
    if (
      !cookie ||
      typeof cookie.name !== "string" ||
      !cookie.name ||
      cookie.name.length > 128 ||
      typeof cookie.value !== "string" ||
      cookie.value.length > 16_384 ||
      typeof cookie.domain !== "string" ||
      !(
        cookie.domain.toLowerCase() === "tabbit.com" ||
        cookie.domain.toLowerCase().endsWith(".tabbit.com")
      )
    ) {
      continue;
    }
    const row = {
      name: cookie.name,
      value: cookie.value,
      domain: cookie.domain,
      path:
        typeof cookie.path === "string" && cookie.path.startsWith("/")
          ? cookie.path
          : "/",
      httpOnly: Boolean(cookie.httpOnly),
      secure: cookie.secure !== false,
    };
    if (Number.isFinite(cookie.expires)) {
      row.expires = cookie.expires;
    }
    if (["Strict", "Lax", "None"].includes(cookie.sameSite)) {
      row.sameSite = cookie.sameSite;
    }
    rows.push(row);
  }
  return rows;
}

/**
 * Tabbit's extension token is unavailable when a persistent profile is
 * cloned while the user's browser is still open. Its installed LocalAgent can
 * read the same browser's cookies without closing windows. Transfer the
 * cookies directly between processes and return only a count to callers.
 */
export function syncTabbitCookiesFromLocalAgent(
  context,
  {
    env = process.env,
    platform = process.platform,
    existsSync = fs.existsSync,
    spawnSyncImpl = spawnSync,
  } = {},
) {
  const cli = localAgentCliPath(env, platform);
  if (!cli || !existsSync(cli)) {
    return Promise.resolve(0);
  }

  let result;
  try {
    result = spawnSyncImpl(
      cli,
      [
        "nodejs",
        "--task",
        TASK_NAME,
        "--timeout-ms",
        "30000",
      ],
      {
        input: COOKIE_PROGRAM,
        encoding: "utf8",
        env,
        timeout: 35_000,
        windowsHide: true,
        stdio: ["pipe", "pipe", "pipe"],
        maxBuffer: 2 * 1024 * 1024,
      },
    );
  } catch {
    return Promise.resolve(0);
  } finally {
    spawnSyncImpl(cli, ["finish", "--task", TASK_NAME, "--discard"], {
      encoding: "utf8",
      env,
      timeout: 10_000,
      windowsHide: true,
      stdio: ["ignore", "ignore", "ignore"],
    });
  }

  if (!result || result.status !== 0 || !result.stdout) {
    return Promise.resolve(0);
  }
  try {
    const receipt = JSON.parse(result.stdout);
    const value =
      receipt.result?.value ?? receipt.value ?? receipt.result ?? receipt;
    const cookies = normalizedCookies(value);
    if (!cookies.length) {
      return Promise.resolve(0);
    }
    return context.addCookies(cookies).then(() => cookies.length, () => 0);
  } catch {
    return Promise.resolve(0);
  }
}
