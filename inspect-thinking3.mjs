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

  for (const model of ["GLM-5.3-Flash", "MiniMax-M4"]) {
    const row = page.locator(`[role="option"][data-model-selector-hover-card-id="${model}"]`);
    if (!(await row.count())) {
      console.log(model, "row missing");
      continue;
    }
    await row.hover();
    await page.waitForTimeout(1_200);
    const info = await page.evaluate(() => {
      const clean = (s) => (s || "").replace(/\s+/g, " ").trim();
      const cards = Array.from(
        document.querySelectorAll(
          '[data-radix-popper-content-wrapper], [data-slot="hover-card-content"], [data-state="open"]',
        ),
      )
        .filter((el) => el.getAttribute("data-state") === "open" || el.querySelector('[data-state="open"]'))
        .map((el) => ({
          cls: String(el.className).slice(0, 120),
          text: clean(el.innerText).slice(0, 800),
          html: el.outerHTML.slice(0, 3000),
        }));
      const levelButtons = Array.from(document.querySelectorAll("button"))
        .filter((b) => /^(低|中|高|超高|最高)$/.test(clean(b.innerText)))
        .map((b) => ({
          text: clean(b.innerText),
          cls: String(b.className).slice(0, 160),
          html: b.outerHTML.slice(0, 500),
        }));
      const sliders = Array.from(document.querySelectorAll('[role="slider"], input[type="range"], [data-radix-slider]')).map(
        (el) => ({ attrs: el.getAttributeNames().map((a) => `${a}=${el.getAttribute(a)}`).join(" "), html: el.outerHTML.slice(0, 400) }),
      );
      return { cards, levelButtons, sliders };
    });
    console.log(`\n=== ${model} ===`);
    console.log(JSON.stringify(info, null, 2).slice(0, 9000));
    await page.mouse.move(500, 300);
    await page.waitForTimeout(500);
  }
} finally {
  await context.close();
}
