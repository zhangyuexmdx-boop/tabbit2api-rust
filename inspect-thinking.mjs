import { launchTabbitSession, openPage } from "./src/tabbit-session.js";
import { LAB_PROFILE_DIR } from "./src/config.js";

const context = await launchTabbitSession(LAB_PROFILE_DIR, { headless: false });
try {
  const page = await openPage(context, "https://web.tabbit.com/chat/new");
  await page.waitForTimeout(6_000);

  const before = await page.evaluate(() => {
    const buttons = Array.from(document.querySelectorAll("button")).map((b) => ({
      text: (b.innerText || "").replace(/\s+/g, " ").trim().slice(0, 120),
      aria: b.getAttribute("aria-label"),
      popup: b.getAttribute("aria-haspopup"),
      id: b.id,
      cls: String(b.className).slice(0, 120),
      html: b.outerHTML.slice(0, 400),
    }));
    return buttons.filter((b) => /GLM|默认|Flash|低|中|高|思考/.test(`${b.text} ${b.aria} ${b.id}`));
  });
  console.log("CANDIDATE_BUTTONS:", JSON.stringify(before, null, 2));

  const modelButton = page
    .locator('button[aria-haspopup="dialog"]')
    .filter({ hasText: /MiniMax|GLM|DeepSeek|Kimi|Qwen|Doubao|Default|默认/ })
    .first();
  if (await modelButton.count()) {
    await modelButton.click();
    await page.waitForTimeout(1_500);
    const dialog = await page.evaluate(() => {
      const nodes = Array.from(document.querySelectorAll('[role="dialog"], [data-radix-popper-content-wrapper], [data-state="open"]'));
      const texts = nodes.map((n) => ({
        cls: String(n.className).slice(0, 120),
        text: (n.innerText || "").replace(/\s+/g, " ").trim().slice(0, 1200),
      }));
      const levelButtons = Array.from(document.querySelectorAll("button, [role='option'], [role='menuitem']"))
        .filter((n) => /^(低|中|高|超高|最高|low|medium|high|xhigh|max)$/i.test((n.innerText || "").trim()))
        .map((n) => ({
          text: (n.innerText || "").trim(),
          role: n.getAttribute("role"),
          cls: String(n.className).slice(0, 160),
          html: n.outerHTML.slice(0, 500),
        }));
      return { texts, levelButtons };
    });
    console.log("DIALOG:", JSON.stringify(dialog, null, 2));
  } else {
    console.log("model button not found");
  }
} finally {
  await context.close();
}
