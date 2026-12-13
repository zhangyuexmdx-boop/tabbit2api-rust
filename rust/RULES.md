# Port rules

Behavior the port must keep exactly, learned from corrections. Every agent prompt rust-anything writes includes these rules. Edit them by hand, or add one with `rust-anything rules --add`.

- JS \b is an ASCII word boundary ([A-Za-z0-9_]); Rust regex \b is Unicode aware, so it must be translated to lookarounds and matched with fancy-regex, which supports look-around while the regex crate does not.
- A port must read the original's own field values (supports_images, supports_tools, support_thinking, model_access_type) instead of hardcoding descriptor defaults; catalog descriptors lost model_access_type that way.
- Values JSON cannot express travel as one-key markers ($undefined, $num, $utf16, $map, $bytes, ...); the Rust side emits them verbatim and index.cjs revives them, so a port may return {"$map": [...]} for a JS Map.
- Never enable a napi port of a function that takes live Node objects (http.IncomingMessage, ServerResponse): the generated argument encoder walks them and requests/responses are cyclic, so the gateway stack-overflows only at runtime (recordings use plain JSON and cannot catch it). Keep those functions in JS or change the port to accept plain data.
- Live req/res objects must cross the napi boundary as plain data: snapshot a request first ({ url, headers }) before calling a ported pure helper, and for stream writers build the SSE frames in Rust as strings while JS performs writeHead/write/end. After hand-wiring a crate this way, do not run `enable` on it: enable would replace the adapter with the raw native assignment and reintroduce the cyclic-encoder crash.
