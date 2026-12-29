import { createRequire } from "node:module";

let __nativeHttpUtils = null;
try {
  __nativeHttpUtils = createRequire(import.meta.url)("../rust/http-utils-rs/index.cjs");
} catch {
  __nativeHttpUtils = null;
}
const __nativeHttpUtilsOn = Boolean(__nativeHttpUtils) &&
  process.env.RUST_ANYTHING_MODE !== "old" &&
  process.env.RUST_ANYTHING_UNIT_HTTP_UTILS !== "original";

// Live IncomingMessage objects are cyclic; the napi encoder must only see plain data.
function toPlainRequest(req) {
  if (req === null || req === undefined) return req;
  const headers = req.headers;
  let plainHeaders = headers;
  if (headers && typeof headers === "object" && !Array.isArray(headers)) {
    plainHeaders = {};
    for (const key of Object.keys(headers)) plainHeaders[key] = headers[key];
  }
  return { url: req.url, headers: plainHeaders };
}

const MAX_JSON_BODY_BYTES = Number(
  process.env.TABBIT_MAX_BODY_BYTES || 64 * 1024 * 1024,
);

export function readJson(req) {
  return new Promise((resolve, reject) => {
    let body = "";
    let bytes = 0;
    let settled = false;
    const fail = (error) => {
      if (settled) {
        return;
      }
      settled = true;
      reject(error);
    };
    req.on("data", (chunk) => {
      if (settled) {
        return;
      }
      bytes += chunk.length;
      if (bytes > MAX_JSON_BODY_BYTES) {
        const error = new Error(
          `Request body exceeds the ${Math.round(MAX_JSON_BODY_BYTES / (1024 * 1024))} MiB limit.`,
        );
        error.statusCode = 413;
        fail(error);
        req.destroy();
        return;
      }
      body += chunk;
    });
    req.on("end", () => {
      if (settled) {
        return;
      }
      settled = true;
      try {
        resolve(body ? JSON.parse(body) : {});
      } catch (error) {
        reject(error);
      }
    });
    req.on("error", fail);
  });
}

/// Writes that never throw: a client that vanished mid-stream must not reach the session logic
/// (or a timer) as an exception.
export function safeWrite(res, chunk) {
  if (res.writableEnded || res.destroyed) {
    return false;
  }
  try {
    res.write(chunk);
    return true;
  } catch {
    return false;
  }
}

export function safeEnd(res) {
  try {
    if (!res.writableEnded) {
      res.end();
    }
  } catch {
    // Client already disconnected.
  }
}

export function writeJson(res, statusCode, payload, headers = {}) {
  // An error can surface after a stream (or any answer) already sent its headers. Writing a
  // second status then throws ERR_HTTP_HEADERS_SENT, and that throw used to leave the server
  // process dead. A late answer can only end the response it already started.
  if (res.writableEnded) {
    return;
  }
  if (res.headersSent) {
    res.end();
    return;
  }
  res.writeHead(statusCode, {
    "content-type": "application/json; charset=utf-8",
    ...headers,
  });
  res.end(JSON.stringify(payload));
}

export function extractBearerToken(req) {
  if (__nativeHttpUtilsOn) return __nativeHttpUtils.extractBearerToken(toPlainRequest(req));
  const authorization = req.headers.authorization;
  if (typeof authorization !== "string") {
    return "";
  }

  const match = authorization.match(/^Bearer\s+(.+)$/i);
  return match ? match[1].trim() : "";
}

export function extractAnthropicApiKey(req) {
  if (__nativeHttpUtilsOn) return __nativeHttpUtils.extractAnthropicApiKey(toPlainRequest(req));
  const header = req.headers["x-api-key"];
  return typeof header === "string" ? header.trim() : "";
}

export function isAnthropicRequest(req) {
  if (__nativeHttpUtilsOn) return __nativeHttpUtils.isAnthropicRequest(toPlainRequest(req));
  const path = normalizedPathname(req);
  return Boolean(
    req.headers["anthropic-version"] ||
      req.headers["x-api-key"] ||
      path === "/v1/messages" ||
      path === "/v1/messages/count_tokens" ||
      path.startsWith("/v1/models/"),
  );
}

export function normalizedPathname(req) {
  if (__nativeHttpUtilsOn) return __nativeHttpUtils.normalizedPathname(toPlainRequest(req));
  const rawPath = new URL(req.url || "/", "http://127.0.0.1").pathname;
  return rawPath.startsWith("/v1/v1/")
    ? rawPath.replace(/^\/v1\/v1\//, "/v1/")
    : rawPath;
}

export function isAuthorized(req, apiKey) {
  if (__nativeHttpUtilsOn) return __nativeHttpUtils.isAuthorized(toPlainRequest(req), apiKey);
  const bearer = extractBearerToken(req);
  const anthropic = extractAnthropicApiKey(req);
  return bearer === apiKey || anthropic === apiKey;
}

export function writeOpenAiError(
  res,
  statusCode,
  message,
  type = "api_error",
  headers = {},
) {
  writeJson(
    res,
    statusCode,
    {
      error: {
        message,
        type,
      },
    },
    headers,
  );
}

export function writeAnthropicError(
  res,
  statusCode,
  message,
  type = "invalid_request_error",
  headers = {},
) {
  writeJson(
    res,
    statusCode,
    {
      type: "error",
      error: {
        type,
        message,
      },
    },
    headers,
  );
}

export function writeAuthenticationError(res, protocol) {
  if (protocol === "anthropic") {
    writeAnthropicError(
      res,
      401,
      "Missing or invalid API key.",
      "authentication_error",
    );
    return;
  }

  writeOpenAiError(
    res,
    401,
    "Missing or invalid API key.",
    "authentication_error",
    {
      "www-authenticate": 'Bearer realm="tabbit-local-gateway"',
    },
  );
}
