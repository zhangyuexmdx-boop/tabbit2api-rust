import { launchTabbitSession } from "./src/tabbit-session.js";
import { LAB_PROFILE_DIR } from "./src/config.js";

const sessionUrl =
  process.env.TABBIT_SESSION_URL ||
  "https://web.tabbit.com/session/8cbc5efe-ffcc-4eb8-b904-adf99751e23f";
const context = await launchTabbitSession(LAB_PROFILE_DIR, { headless: false });
try {
  const page = await context.newPage();
  await page.goto(sessionUrl, { waitUntil: "domcontentloaded", timeout: 60_000 });
  await page.waitForTimeout(6_000);
  const info = await page.evaluate(() => {
    const truncate = (text, n = 1600) =>
      (text || "").replace(/\s+/g, " ").trim().slice(0, n);
    const describe = (element) => {
      if (!element) return null;
      return {
        tag: element.tagName,
        className: element.className?.toString().slice(0, 200),
        dataMessageType: element.getAttribute("data-message-type"),
        dataMessageId: element.getAttribute("data-message-id"),
        text: truncate(element.innerText, 600),
        html: truncate(element.outerHTML, 1600),
      };
    };
    const typed = Array.from(document.querySelectorAll("[data-message-type]"));
    return {
      url: location.href,
      title: document.title,
      typedCount: typed.length,
      typed: typed.map(describe),
      markdownRenderers: document.querySelectorAll(".markdown-renderer").length,
      actionBars: document.querySelectorAll('[data-message-action-bar="true"]').length,
      sendButton: Boolean(document.querySelector("#ChatSendButton")),
      chipEditor: Boolean(document.querySelector('[data-chip-editor="true"]')),
      bodyText: truncate(document.body.innerText, 1200),
    };
  });
  console.log(JSON.stringify(info, null, 2));
  await page.screenshot({ path: "inspect-assistant.png", fullPage: false });
} finally {
  await context.close();
}
