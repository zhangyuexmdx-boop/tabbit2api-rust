import fs from "node:fs";

// Real-shaped requests for src/http-utils.js. Response-writing helpers stay in JS.
const U = { $undefined: true };
const cases = [];
const push = (fn, args) => cases.push({ fn, args });
const bearer = (authorization) => push("extractBearerToken", [{ headers: { authorization } }]);
const apiKey = (value) => push("extractAnthropicApiKey", [{ headers: { "x-api-key": value } }]);
const sniff = (req) => push("isAnthropicRequest", [req]);
const pathOf = (url) => push("normalizedPathname", [{ url }]);
const auth = (req, key) => push("isAuthorized", [req, key]);

// extractBearerToken
bearer("Bearer sk-tabbit-local");
bearer("bearer sk-tabbit-local");
bearer("BEARER   sk-x  ");
bearer("Bearer\tsk-x");
bearer("Bearer");
bearer("Bearer ");
bearer("Bearer  ");
bearer("Basic sk-x");
bearer("  Bearer sk-x");
bearer("Bearer sk-x trailing");
bearer("Bearer sk-x\n");
bearer("Bearer sk-x\r\n");
bearer("Bearer a\tb");
bearer("Bearer " + "x".repeat(200));
bearer("");
bearer(5);
bearer(null);
bearer(undefined);
bearer({ $undefined: true });

// extractAnthropicApiKey
apiKey("  sk-ant  ");
apiKey("");
apiKey(5);
apiKey(null);
apiKey(undefined);
push("extractAnthropicApiKey", [{ headers: {} }]);

// shape errors
push("extractBearerToken", [null]);
push("extractBearerToken", [{}]);
push("extractBearerToken", [{ headers: null }]);
push("extractBearerToken", ["just a string"]);
push("extractBearerToken", [42]);
push("extractBearerToken", [{ headers: "abc" }]);
push("extractAnthropicApiKey", [null]);
push("extractAnthropicApiKey", [{ headers: { "x-api-key": 7 } }]);

// normalizedPathname
["/v1/messages", "/v1/v1/messages", "/v1/v1/models/x", "/v1/models/gpt-4o",
 "/v1/models/", "/V1/messages", "v1/models/x", "/a/../v1/messages", "//host/v1/messages",
 "http://127.0.0.1:50124/v1/messages?q=1", "http://example.com/v1/responses#f",
 "/v1//models//x", "/v1/models/%E4%B8%AD", "/v1/models/a b", "", "/"].forEach(pathOf);
pathOf(undefined);
pathOf(null);
pathOf(5);
push("normalizedPathname", [{}]);
push("normalizedPathname", [null]);

// isAnthropicRequest
sniff({ url: "/v1/messages", headers: {} });
sniff({ url: "/v1/messages/count_tokens", headers: {} });
sniff({ url: "/v1/models/x", headers: {} });
sniff({ url: "/v1/models", headers: {} });
sniff({ url: "/v1/chat/completions", headers: {} });
sniff({ url: "/v1/v1/messages", headers: {} });
sniff({ url: "/x", headers: { "anthropic-version": "2023-06-01" } });
sniff({ url: "/x", headers: { "x-api-key": "k" } });
sniff({ url: "/x", headers: { "x-api-key": "" } });
sniff({ url: "/x", headers: { "anthropic-version": 0 } });
sniff({ url: "/x", headers: { "anthropic-version": "0" } });
sniff(null);

// isAuthorized
auth({ headers: { authorization: "Bearer sk-1" } }, "sk-1");
auth({ headers: { authorization: "Bearer sk-1" } }, "sk-2");
auth({ headers: { "x-api-key": " sk-1 " } }, "sk-1");
auth({ headers: { authorization: "Bearer a", "x-api-key": "b" } }, "b");
auth({ headers: {} }, "sk-1");
auth({ headers: {} }, undefined);
auth(null, "sk-1");

fs.writeFileSync(new URL("./http-utils-inputs.jsonl", import.meta.url), `${cases.map((c) => JSON.stringify(c)).join("\n")}\n`);
console.log(`wrote ${cases.length} cases`);
