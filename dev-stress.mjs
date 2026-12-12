const base = process.env.TABBIT_BASE_URL || "http://127.0.0.1:50124";
const key = process.env.TABBIT_API_KEY;
const model = process.env.TABBIT_MODEL || "tabbit/GLM-5.4";
const headers = {
  Authorization: `Bearer ${key}`,
  "Content-Type": "application/json",
};

const system = `${"You are a coding agent. Follow repository conventions carefully. ".repeat(400)}`;
const tools = [
  {
    type: "function",
    function: {
      name: "read_file",
      description: "Read a file from the workspace",
      parameters: {
        type: "object",
        properties: { path: { type: "string" } },
        required: ["path"],
      },
    },
  },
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
];

const res = await fetch(`${base}/v1/chat/completions`, {
  method: "POST",
  headers,
  body: JSON.stringify({
    model,
    messages: [
      { role: "system", content: system },
      { role: "user", content: "调用 get_weather 查询北京天气，不要直接回答。" },
    ],
    tools,
    tool_choice: { type: "function", function: { name: "get_weather" } },
  }),
});
const text = await res.text();
console.log("system chars:", system.length, "status:", res.status);
console.log(text.slice(0, 1500));
