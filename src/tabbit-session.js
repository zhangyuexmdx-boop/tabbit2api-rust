import fs from "node:fs/promises";
import path from "node:path";
import { chromium } from "playwright";

import {
  CHATGPTBOX_PANEL_URL,
  MAXAI_POPUP_URL,
  OUTPUT_DIR,
  TABBIT_EXECUTABLE,
} from "./config.js";

function isVisibleElement(element) {
  const style = globalThis.getComputedStyle(element);
  const rect = element.getBoundingClientRect();
  return (
    style.display !== "none" &&
    style.visibility !== "hidden" &&
    Number(style.opacity) !== 0 &&
    rect.width > 0 &&
    rect.height > 0
  );
}

function resolveHeadless(options) {
  if (typeof options.headless === "boolean") {
    return options.headless;
  }

  const envValue = String(process.env.TABBIT_HEADLESS ?? "").toLowerCase();
  return !(envValue === "0" || envValue === "false" || envValue === "no");
}

export async function launchTabbitSession(profileDir, options = {}) {
  const headless = resolveHeadless(options);
  const args = [
    // The machine may carry a system proxy that does not forward web.tabbit.com (the gateway's
    // own HTTP client bypasses it too); Chromium honours it by default and the page fails with
    // ERR_CONNECTION_CLOSED. The automation browser talks to the site directly.
    "--no-proxy-server",
    "--no-first-run",
    "--disable-background-networking",
    "--disable-component-update",
    "--disable-blink-features=AutomationControlled",
    "--disable-background-timer-throttling",
    "--disable-backgrounding-occluded-windows",
    "--disable-renderer-backgrounding",
  ];

  if (!headless && process.env.TABBIT_WINDOW_OFFSCREEN !== "0") {
    // Keep the automation window out of sight when a headed session is forced.
    args.push("--window-position=-32000,-32000");
  }

  const context = await chromium.launchPersistentContext(profileDir, {
    executablePath: TABBIT_EXECUTABLE,
    headless,
    viewport: null,
    ignoreDefaultArgs: ["--disable-extensions", "--enable-automation"],
    args,
  });

  return context;
}

export async function openPage(context, targetUrl) {
  const page = await context.newPage();
  try {
    await page.goto(targetUrl, { waitUntil: "domcontentloaded", timeout: 60_000 });
  } catch (error) {
    // The web app may redirect (last session) while this navigation is still settling.
    if (!/interrupted by another navigation|ERR_ABORTED/i.test(String(error?.message || error))) {
      throw error;
    }
    await page.waitForLoadState("domcontentloaded", { timeout: 15_000 }).catch(() => {});
  }
  return page;
}

export async function inspectInteractiveElements(page) {
  return page.evaluate(() => {
    const selectors = [
      "textarea",
      "input",
      "[contenteditable='true']",
      "button",
      "[role='button']",
      "a",
    ];

    return selectors.flatMap((selector) =>
      Array.from(document.querySelectorAll(selector))
        .filter((element) => isVisibleElement(element))
        .slice(0, 30)
        .map((element, index) => ({
          selector,
          index,
          tagName: element.tagName,
          type: element.getAttribute("type"),
          role: element.getAttribute("role"),
          id: element.id,
          name: element.getAttribute("name"),
          placeholder: element.getAttribute("placeholder"),
          ariaLabel: element.getAttribute("aria-label"),
          text: (element.textContent || "").trim().slice(0, 160),
        })),
    );
  });
}

export async function saveProbeArtifacts(page, stem) {
  await fs.mkdir(OUTPUT_DIR, { recursive: true });
  const screenshotPath = path.join(OUTPUT_DIR, `${stem}.png`);
  const htmlPath = path.join(OUTPUT_DIR, `${stem}.html`);
  const jsonPath = path.join(OUTPUT_DIR, `${stem}.json`);

  const summary = {
    url: page.url(),
    title: await page.title(),
    interactiveElements: await inspectInteractiveElements(page),
  };

  await page.screenshot({ path: screenshotPath, fullPage: true });
  await fs.writeFile(htmlPath, await page.content(), "utf8");
  await fs.writeFile(jsonPath, JSON.stringify(summary, null, 2), "utf8");

  return {
    htmlPath,
    jsonPath,
    screenshotPath,
    summary,
  };
}

export async function probeExtensionPages(context) {
  const targets = [
    { name: "maxai-popup", url: MAXAI_POPUP_URL },
    { name: "chatgptbox-panel", url: CHATGPTBOX_PANEL_URL },
  ];

  const results = [];
  for (const target of targets) {
    const page = await context.newPage();
    try {
      await page.goto(target.url, {
        waitUntil: "domcontentloaded",
        timeout: 60_000,
      });
      await page.waitForTimeout(4_000);
      results.push({
        name: target.name,
        ok: true,
        ...(await saveProbeArtifacts(page, target.name)),
      });
    } catch (error) {
      results.push({
        name: target.name,
        ok: false,
        url: target.url,
        error: error instanceof Error ? error.message : String(error),
      });
    } finally {
      await page.close();
    }
  }

  return results;
}
