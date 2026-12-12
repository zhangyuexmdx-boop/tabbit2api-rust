import { createServer } from "node:http";

const port = Number(process.env.PORT || 50199);

createServer((req, res) => {
  res.writeHead(200, { "content-type": "application/json" });
  res.end(JSON.stringify({ ok: true, path: req.url }));
}).listen(port, "127.0.0.1", () => {
  console.log(`smoke listening on ${port}`);
});