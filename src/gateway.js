import { pathToFileURL } from "node:url";

import { createGatewayServer } from "./gateway-app.js";
import { validateGatewayConfig } from "./config-validation.js";
import { installRealtimeServer } from "./openai-realtime.js";
import { runGatewaySession } from "./session-core.js";
import { executeServerToolUse } from "./server-tools.js";
import { sendPromptToTabbit, deleteGatewayRoom, getGatewayModelCatalog } from "./tabbit-web-bridge.js";

function createDefaultRunGatewaySession() {
  return (normalizedRequest, options) =>
    runGatewaySession(
      normalizedRequest,
      {
        sendPromptToTabbit,
        executeServerToolUse,
        deleteRoom: deleteGatewayRoom,
      },
      options,
    );
}

export function startGateway(options = {}) {
  // A single unhandled error used to kill the whole gateway (Node exits on it by default),
  // turning every later request into a front-door 502. Stay up and leave the trace in the log.
  process.on("unhandledRejection", (reason) => {
    console.error(
      `[tabbit-gateway] unhandled rejection: ${
        reason instanceof Error ? reason.stack || reason.message : String(reason)
      }`,
    );
  });
  process.on("uncaughtException", (error) => {
    console.error(`[tabbit-gateway] uncaught exception: ${error?.stack || error}`);
  });

  const port = Number(options.port ?? process.env.PORT ?? 50124);
  const host = options.host ?? process.env.HOST ?? "127.0.0.1";
  const apiKey = options.apiKey ?? process.env.TABBIT_API_KEY;
  const runSession = options.runGatewaySession || createDefaultRunGatewaySession();

  const server = createGatewayServer({
    apiKey,
    runGatewaySession: runSession,
  });
  installRealtimeServer(server, {
    apiKey,
    runGatewaySession: runSession,
  });

  server.listen(port, host, () => {
    console.log(`Tabbit2API gateway listening on http://${host}:${port}`);
    for (const warning of validateGatewayConfig()) {
      console.warn(`[tabbit-config] ${warning}`);
    }
  });

  const canaryMs = Number(process.env.TABBIT_CANARY_MS || 0);
  if (canaryMs > 0) {
    let lastFailure = null;
    setInterval(async () => {
      try {
        const models = await getGatewayModelCatalog();
        if (lastFailure !== null) {
          console.log("[tabbit-canary] recovered");
          lastFailure = null;
        }
        console.log(`[tabbit-canary] ok models=${models.length}`);
      } catch (error) {
        const message = String(error?.message || error);
        // A closed browser answers the same way every round; log the change, not the repeat.
        if (message !== lastFailure) {
          console.error(`[tabbit-canary] failed: ${message}`);
          lastFailure = message;
        }
      }
    }, canaryMs).unref?.();
  }

  return server;
}

if (
  process.argv[1] &&
  import.meta.url === pathToFileURL(process.argv[1]).href
) {
  startGateway();
}
