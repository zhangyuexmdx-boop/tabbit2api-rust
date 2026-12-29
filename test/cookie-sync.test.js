import assert from "node:assert/strict";
import test from "node:test";

import {
  localAgentCliPath,
  syncTabbitCookiesFromLocalAgent,
} from "../src/tabbit-cookie-sync.js";
import { ensureLiveSessionCookies } from "../src/tabbit-web-bridge.js";

test("LocalAgent cookie sync transfers Tabbit cookies without returning their values", async () => {
  const calls = [];
  const added = [];
  const context = {
    addCookies: async (rows) => {
      added.push(...rows);
    },
  };
  const spawnSyncImpl = (command, args, options) => {
    calls.push({ command, args });
    if (args[0] === "finish") {
      return { status: 0, stdout: "{}" };
    }
    assert.match(options.input, /context\.cookies\("https:\/\/web\.tabbit\.com"\)/);
    return {
      status: 0,
      stdout: JSON.stringify({
        status: "ok",
        value: [
          {
            name: "token",
            value: "private-cookie-value",
            domain: "web.tabbit.com",
            path: "/",
            httpOnly: true,
            secure: true,
            sameSite: "Lax",
          },
          {
            name: "ignored",
            value: "private-cookie-value",
            domain: "example.com",
            path: "/",
          },
        ],
      }),
    };
  };

  const count = await syncTabbitCookiesFromLocalAgent(context, {
    env: { LOCALAPPDATA: "C:\\Users\\tester\\AppData\\Local" },
    platform: "win32",
    existsSync: () => true,
    spawnSyncImpl,
  });

  assert.equal(count, 1);
  assert.equal(added.length, 1);
  assert.equal(added[0].domain, "web.tabbit.com");
  assert.equal(calls.length, 2);
  assert.equal(calls[0].args[0], "nodejs");
  assert.deepEqual(calls[1].args, [
    "finish",
    "--task",
    "dshf-tabbit2api-session-sync",
    "--discard",
  ]);
  assert.equal(JSON.stringify(count).includes("private-cookie-value"), false);
});

test("LocalAgent cookie sync degrades when the installed CLI is absent", async () => {
  const count = await syncTabbitCookiesFromLocalAgent(
    { addCookies: async () => assert.fail("must not add cookies") },
    {
      env: { LOCALAPPDATA: "C:\\Users\\tester\\AppData\\Local" },
      platform: "win32",
      existsSync: () => false,
    },
  );
  assert.equal(count, 0);
  assert.equal(
    localAgentCliPath(
      { LOCALAPPDATA: "C:\\Users\\tester\\AppData\\Local" },
      "win32",
    ),
    "C:\\Users\\tester\\AppData\\Local\\Tabbit\\LocalAgent\\bin\\tabbit-cli.exe",
  );
});

test("forced refresh re-syncs cookies even when a session result is cached", async () => {
  let syncCalls = 0;
  const bridge = { context: {}, sessionCookiesPromise: Promise.resolve(0) };
  const count = await ensureLiveSessionCookies(bridge, null, {
    force: true,
    syncCookies: async () => {
      syncCalls += 1;
      return 3;
    },
  });
  assert.equal(count, 3);
  assert.equal(syncCalls, 1);
});

test("non-forced refresh reuses the cached session cookie promise without re-syncing", async () => {
  let syncCalls = 0;
  const bridge = { context: {}, sessionCookiesPromise: Promise.resolve(7) };
  const count = await ensureLiveSessionCookies(bridge, null, {
    syncCookies: async () => {
      syncCalls += 1;
      return 1;
    },
  });
  assert.equal(count, 7);
  assert.equal(syncCalls, 0);
});
