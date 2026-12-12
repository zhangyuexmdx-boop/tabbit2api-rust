import { launchTabbitSession } from "./src/tabbit-session.js";
import { LAB_PROFILE_DIR } from "./src/config.js";

const urls = [
  "https://web.tabbit.com/chat/new",
  "https://web.tabbit.ai/chat/new",
];

const context = await launchTabbitSession(LAB_PROFILE_DIR, { headless: false });
try {
  const page = await context.newPage();
  for (const url of urls) {
    try {
      await page.goto(url, { waitUntil: "domcontentloaded", timeout: 60_000 });
      await page.waitForTimeout(5_000);
      const info = await page.evaluate(async () => {
        let loginState = null;
        try {
          const tabSignin = globalThis.chrome?.tabSignin;
          loginState =
            tabSignin && typeof tabSignin.getLoginState === "function"
              ? await tabSignin.getLoginState()
              : null;
        } catch (error) {
          loginState = { error: String(error) };
        }
        return {
          url: location.href,
          title: document.title,
          nextChunks: Array.isArray(globalThis.webpackChunk_N_E),
          sendButton: Boolean(document.querySelector("#ChatSendButton")),
          chipEditor: Boolean(document.querySelector('[data-chip-editor="true"]')),
          assistantCount: document.querySelectorAll('[data-message-type="assistant"]').length,
          modelNameAttr: Boolean(document.querySelector("[data-model-selector-model-name]")),
          bodyText: (document.body.innerText || "").slice(0, 240),
          loginState,
        };
      });
      console.log(JSON.stringify({ requested: url, ...info }, null, 2));
    } catch (error) {
      console.log(JSON.stringify({ requested: url, error: String(error) }));
    }
  }
} finally {
  await context.close();
}
