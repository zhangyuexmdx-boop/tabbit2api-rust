const base = process.env.TABBIT_BASE_URL || "http://127.0.0.1:50124";
const key = process.env.TABBIT_API_KEY;
const headers = {
  Authorization: `Bearer ${key}`,
  "Content-Type": "application/json",
};

const cases = [
  ["tabbit/GLM-5.3-Flash", "low"],
  ["tabbit/GLM-5.3-Flash", "max"],
  ["tabbit/MiniMax-M4", "medium"],
  ["tabbit/MiniMax-M4", "max"],
];

for (const [model, effort] of cases) {
  const startedAt = Date.now();
  const res = await fetch(`${base}/v1/chat/completions`, {
    method: "POST",
    headers,
    body: JSON.stringify({
      model,
      messages: [{ role: "user", content: "只回复OK" }],
      reasoning_effort: effort,
      max_tokens: 32,
    }),
  });
  const text = await res.text();
  console.log(
    `\n${model} effort=${effort} status=${res.status} ms=${Date.now() - startedAt}`,
  );
  console.log(text.slice(0, 400));
}
