import { launchTabbitSession, openPage } from "./src/tabbit-session.js";
import { LAB_PROFILE_DIR } from "./src/config.js";

const context = await launchTabbitSession(LAB_PROFILE_DIR, { headless: false });
try {
  const page = await openPage(context, "https://web.tabbit.com/chat/new");
  await page.waitForTimeout(6_000);
  const modelButton = page
    .locator('button[aria-haspopup="dialog"]')
    .filter({ hasText: /MiniMax|GLM|DeepSeek|Kimi|Qwen|Doubao|Default|默认/ })
    .first();
  await modelButton.click();
  await page.waitForTimeout(1_200);

  const info = await page.evaluate(() => {
    const clean = (s) => (s || "").replace(/\s+/g, " ").trim();
    const short = (el, n = 900) => el.outerHTML.slice(0, n);
    const rows = Array.from(document.querySelectorAll("*"))
      .filter((el) => clean(el.textContent) === "GLM-5.3-Flash")
      .map((el) => ({ tag: el.tagName, cls: String(el.className).slice(0, 100), html: short(el, 500) }));
    const rowAncestors = [];
    for (const el of Array.from(document.querySelectorAll("*")).filter((e) => clean(e.textContent) === "GLM-5.3-Flash")) {
      let node = el;
      for (let i = 0; i < 5 && node; i += 1) {
        rowAncestors.push({ level: i, tag: node.tagName, cls: String(node.className).slice(0, 140), html: short(node, 1200) });
        node = node.parentElement;
      }
    }
    const levelTexts = Array.from(document.querySelectorAll("*"))
      .filter((el) => el.children.length === 0 && /^(低|中|高|超高|最高)$/.test(clean(el.textContent)))
      .map((el) => ({ text: clean(el.textContent), tag: el.tagName, cls: String(el.className).slice(0, 140), html: short(el, 500) }));
    const attrs = Array.from(document.querySelectorAll("[data-thinking-level], [data-level], [data-effort], [aria-label*='思考'], [aria-label*='强度']"))
      .map((el) => ({ tag: el.tagName, attrs: el.getAttributeNames().filter((a) => /think|level|effort|aria/.test(a)).map((a) => `${a}=${el.getAttribute(a)}`).join(" "), html: short(el, 400) }));
    return { rows, rowAncestors, levelTexts, attrs };
  });
  console.log(JSON.stringify(info, null, 2).slice(0, 14000));
} finally {
  await context.close();
}
