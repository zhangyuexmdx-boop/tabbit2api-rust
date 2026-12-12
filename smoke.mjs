const base = process.env.TABBIT_BASE_URL || "http://127.0.0.1:50124";
const key = process.env.TABBIT_API_KEY;
const headers = {
  Authorization: `Bearer ${key}`,
  "Content-Type": "application/json",
};

const models = await (await fetch(`${base}/v1/models`, { headers })).json();
const available = models.data.filter(
  (m) => m.available_in_tabbit_catalog && m.id !== "tabbit/priority",
);
console.log("AVAILABLE:", available.map((m) => m.id).join(", "));

const model = process.env.TABBIT_MODEL || available[0]?.id || "tabbit/priority";
const startedAt = Date.now();
const res = await fetch(`${base}/v1/chat/completions`, {
  method: "POST",
  headers,
  body: JSON.stringify({
    model,
    messages: [{ role: "user", content: "只回复两个字：可用" }],
    stream: false,
  }),
});
const text = await res.text();
console.log("MODEL:", model, "STATUS:", res.status, "MS:", Date.now() - startedAt);
console.log(text.slice(0, 2000));
