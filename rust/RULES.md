# Port rules

Behavior the port must keep exactly, learned from corrections. Every agent prompt rust-anything writes includes these rules. Edit them by hand, or add one with `rust-anything rules --add`.

- JS \b is an ASCII word boundary ([A-Za-z0-9_]); Rust regex \b is Unicode aware, so it must be translated to lookarounds and matched with fancy-regex, which supports look-around while the regex crate does not.
- A port must read the original's own field values (supports_images, supports_tools, support_thinking, model_access_type) instead of hardcoding descriptor defaults; catalog descriptors lost model_access_type that way.
- Values JSON cannot express travel as one-key markers ($undefined, $num, $utf16, $map, $bytes, ...); the Rust side emits them verbatim and index.cjs revives them, so a port may return {"$map": [...]} for a JS Map.
