import { launchTabbitSession, openPage } from "./src/tabbit-session.js";
import { LAB_PROFILE_DIR } from "./src/config.js";

const context = await launchTabbitSession(LAB_PROFILE_DIR, { headless: false });
try {
  const page = await openPage(context, "https://web.tabbit.com/chat/new");
  await page.waitForTimeout(5_000);
  const data = await page.evaluate(async () => {
    const response = await fetch("/proxy/v1/model_config/models?a=0", {
      credentials: "include",
    });
    return { status: response.status, body: await response.json() };
  });
  const wanted = /GLM-5\.3-Flash|MiniMax-M4/i;
  const text = JSON.stringify(data, null, 2);
  const models = data.body?.data?.models || data.body?.models || data.body?.data || [];
  const hits = Array.isArray(models)
    ? models.filter((m) => wanted.test(JSON.stringify(m)))
    : [];
  console.log("status:", data.status);
  console.log("models field:", Array.isArray(models) ? models.length : typeof models);
  console.log(JSON.stringify(hits.length ? hits : text.slice(0, 6000), null, 2));
} finally {
  await context.close();
}
