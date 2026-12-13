import fs from "node:fs";
const cases = [];
const sse = (res, run, messages) => cases.push({ fn: "writeAssistantSse", args: [res, run, messages] });

const run = {
  id: "run_1", object: "thread.run", created_at: 1700000000, thread_id: "thread_1",
  assistant_id: "asst_1", status: "completed", model: "gpt-4o", instructions: null,
  tools: [], metadata: {},
};
const msgs = [
  { id: "msg_1", object: "thread.message", thread_id: "thread_1", role: "assistant",
    content: [{ type: "text", text: { value: "hello", annotations: [] } }] },
  { id: "msg_2", object: "thread.message", thread_id: "thread_1", role: "assistant",
    content: [{ type: "text", text: { value: "", annotations: [] } }] },
];

sse({}, run, msgs);
sse({}, run, []);
sse({}, { ...run, status: "queued" }, msgs.slice(0, 1));
sse({}, null, msgs);
sse({}, run, null);
sse({ headersSent: true, writableEnded: true }, run, msgs);
sse("not an object", run, msgs);
sse(null, run, msgs);

fs.writeFileSync(new URL("./openai-assistants-inputs.jsonl", import.meta.url), `${cases.map((c) => JSON.stringify(c)).join("\n")}\n`);
console.log(`wrote ${cases.length} cases`);
