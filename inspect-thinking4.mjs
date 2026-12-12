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
  await page.waitForTimeout(1_000);
  const row = page.locator('[role="option"][data-model-selector-hover-card-id="GLM-5.3-Flash"]');
  await row.hover();
  await page.waitForTimeout(1_200);

  const info = await page.evaluate(() => {
    const clean = (s) => (s || "").replace(/\s+/g, " ").trim();
    const wrapper = Array.from(document.querySelectorAll("[data-radix-popper-content-wrapper]"))
      .find((el) => clean(el.innerText).includes("思考强度"));
    if (!wrapper) return { error: "no thinking card" };
    const options = Array.from(wrapper.querySelectorAll("*"))
      .filter((el) => /^(低|高|最高)$/.test(clean(el.textContent)) && el.children.length <= 1)
      .map((el) => ({
        tag: el.tagName,
        role: el.getAttribute("role"),
        cls: String(el.className).slice(0, 160),
        html: el.outerHTML.slice(0, 600),
      }));
    return { text: clean(wrapper.innerText).slice(0, 500), html: wrapper.outerHTML.slice(0, 9000), options };
  });
  console.log(JSON.stringify(info, null, 2).slice(0, 14000));

  const clicked = await page.evaluate(() => {
    const clean = (s) => (s || "").replace(/\s+/g, " ").trim();
    const wrapper = Array.from(document.querySelectorAll("[data-radix-popper-content-wrapper]"))
      .find((el) => clean(el.innerText).includes("思考强度"));
    if (!wrapper) return { clicked: false };
    const button = Array.from(wrapper.querySelectorAll("button, [role='radio'], [role='option']"))
      .find((el) => clean(el.innerText) === "最高");
    if (!button) return { clicked: false };
    button.click();
    return { clicked: true, tag: button.tagName, role: button.getAttribute("role") };
  });
  await page.waitForTimeout(800);
  const label = await row.locator("[data-model-selector-thinking-label]").innerText().catch(() => null);
  console.log("CLICK:", JSON.stringify(clicked), "ROW_LABEL:", label);
} finally {
  await context.close();
}
