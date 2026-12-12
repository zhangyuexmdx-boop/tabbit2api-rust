const base = process.env.TABBIT_BASE_URL || "http://127.0.0.1:50124";
const key = process.env.TABBIT_API_KEY;
const model = process.env.TABBIT_MODEL || "tabbit/GLM-5.4";
const headers = {
  Authorization: `Bearer ${key}`,
  "Content-Type": "application/json",
};

async function run(label, body) {
  const startedAt = Date.now();
  const res = await fetch(`${base}/v1/chat/completions`, {
    method: "POST",
    headers,
    body: JSON.stringify(body),
  });
  const text = await res.text();
  console.log(`\n[${label}] status=${res.status} ms=${Date.now() - startedAt}`);
  console.log(text.slice(0, 1200));
}

await run("tool-choice", {
  model,
  messages: [
    {
      role: "user",
      content: "请调用 get_weather 工具查询北京天气，不要直接回答。",
    },
  ],
  tools: [
    {
      type: "function",
      function: {
        name: "get_weather",
        description: "查询指定城市天气",
        parameters: {
          type: "object",
          properties: { city: { type: "string" } },
          required: ["city"],
        },
      },
    },
  ],
  tool_choice: { type: "function", function: { name: "get_weather" } },
});

const filler = "背景资料：".repeat(1200);
await run("long-prompt", {
  model,
  messages: [
    { role: "system", content: "你是简洁的助手。" },
    { role: "user", content: `${filler}\n\n最后回答：OK` },
  ],
});
