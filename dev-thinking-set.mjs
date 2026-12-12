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

  for (const [model, target] of [["GLM-5.3-Flash", 1], ["MiniMax-M4", 1]]) {
    await modelButton.click();
    await page.waitForTimeout(800);
    const row = page.locator(`[role="option"][data-model-selector-hover-card-id="${model}"]`);
    await row.hover();
    await page.waitForTimeout(1_000);
    const before = await page.evaluate((modelName) => {
      const clean = (s) => (s || "").replace(/\s+/g, " ").trim();
      const wrapper = Array.from(document.querySelectorAll("[data-radix-popper-content-wrapper]"))
        .find((el) => clean(el.innerText).includes("思考强度"));
      const input = wrapper?.querySelector('input[aria-label="思考强度"]');
      const rowEl = document.querySelector(`[role="option"][data-model-selector-hover-card-id="${modelName}"]`);
      return {
        min: input?.getAttribute("min"),
        max: input?.getAttribute("max"),
        value: input?.value,
        valueText: input?.getAttribute("aria-valuetext"),
        label: clean(rowEl?.querySelector("[data-model-selector-thinking-label]")?.innerText),
        labels: wrapper ? Array.from(wrapper.querySelectorAll(".ThinkingEffortControl_labels__QYKg6 span")).map((s) => clean(s.innerText)) : [],
      };
    }, model);

    const set = await page.evaluate(({ modelName, targetValue }) => {
      const clean = (s) => (s || "").replace(/\s+/g, " ").trim();
      const wrapper = Array.from(document.querySelectorAll("[data-radix-popper-content-wrapper]"))
        .find((el) => clean(el.innerText).includes("思考强度"));
      const input = wrapper?.querySelector('input[aria-label="思考强度"]');
      if (!input) return { ok: false };
      input.focus();
      const setter = Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value").set;
      setter.call(input, String(targetValue));
      input.dispatchEvent(new Event("input", { bubbles: true }));
      input.dispatchEvent(new Event("change", { bubbles: true }));
      return { ok: true };
    }, { modelName: model, targetValue: target });
    await page.waitForTimeout(800);
    const after = await page.evaluate((modelName) => {
      const clean = (s) => (s || "").replace(/\s+/g, " ").trim();
      const wrapper = Array.from(document.querySelectorAll("[data-radix-popper-content-wrapper]"))
        .find((el) => clean(el.innerText).includes("思考强度"));
      const input = wrapper?.querySelector('input[aria-label="思考强度"]');
      const rowEl = document.querySelector(`[role="option"][data-model-selector-hover-card-id="${modelName}"]`);
      return {
        value: input?.value,
        valueText: input?.getAttribute("aria-valuetext"),
        label: clean(rowEl?.querySelector("[data-model-selector-thinking-label]")?.innerText),
      };
    }, model);
    console.log(model, "BEFORE", JSON.stringify(before), "SET", JSON.stringify(set), "AFTER", JSON.stringify(after));
    await page.keyboard.press("Escape");
    await page.mouse.click(500, 300);
    await page.waitForTimeout(400);
  }
} finally {
  await context.close();
}
