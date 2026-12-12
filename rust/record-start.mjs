import fs from "node:fs";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

const rustDir = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.dirname(rustDir);
const localAppData = process.env.LOCALAPPDATA || path.join(process.env.USERPROFILE || "", "AppData", "Local");
const tempDir = process.env.TEMP || process.env.TMP || ".";

const setDefault = (name, value) => {
  if (!process.env[name]) {
    process.env[name] = value;
  }
};

const portArg = process.argv[2];
if (portArg && /^\d+$/.test(portArg)) {
  setDefault("PORT", portArg);
}

// The Rust front door holds our stdin open and closes it when it exits, even after a hard
// kill. Exiting here keeps no browser or Node process behind. Replays start this script
// themselves and never set the flag, so they are unaffected.
if (process.env.TABBIT_PARENT_WATCH === "1") {
  const leave = () => process.exit(0);
  process.stdin.resume();
  process.stdin.on("end", leave);
  process.stdin.on("close", leave);
  process.stdin.on("error", leave);
}

setDefault("TABBIT_EXECUTABLE", path.join(localAppData, "Tabbit Browser", "Application", "Tabbit Browser.exe"));
setDefault("TABBIT_USER_DATA_DIR", path.join(localAppData, "Tabbit", "User Data"));
setDefault("TABBIT_API_KEY", "sk-tabbit-local");
const explicitStateDir = Boolean(process.env.TABBIT_STATE_DIR);
setDefault("TABBIT_STATE_DIR", path.join(tempDir, "tabbit2api-record-state"));
setDefault("TABBIT_ROOM_REUSE", "1");
setDefault("TABBIT_DIRECT_API", "1");
setDefault("TABBIT_UI_FALLBACK", "0");
setDefault("TABBIT_HEADLESS", "1");
setDefault("TABBIT_SEND_TIMEOUT_MS", "60000");
setDefault("TABBIT_RATE_LIMIT_RETRIES", "3");
setDefault("TABBIT_ROUTE_FALLBACK", "0");
setDefault("TABBIT_STRICT_MODELS", "0");
setDefault("TABBIT_DEFAULT_THINKING", "low");

fs.mkdirSync(process.env.TABBIT_STATE_DIR, { recursive: true });
// A recording wipes the shared room state for determinism; a real deployment keeps it (an
// explicit TABBIT_STATE_DIR marks production, so it is neither redirected nor wiped).
if (!explicitStateDir) {
  try {
    fs.unlinkSync(path.join(process.env.TABBIT_STATE_DIR, "room-sessions.json"));
  } catch {
    // A missing state file is the expected starting point.
  }
}

const { main } = await import(pathToFileURL(path.join(repoRoot, "src", "cli.js")).href);
await main(["start", "--host", "127.0.0.1"]);