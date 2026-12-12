// Pins `crypto.randomUUID` to the pinned `Math.random`, so the ids `src/openai-chat.js` builds
// (`chatcmpl_...`, `call_...`) are reproducible across runs. `--pin-clock` pins `Date.now` and
// `Math.random` but not `randomUUID`; without this the recorded ids change every run and
// `buildChatCompletionResponse` can never match.
//
// Load it with `rust-anything record|diff|gate <crate> --node-arg=--import=<this file>`.
import crypto from "node:crypto";

const HEX = "0123456789abcdef";

crypto.randomUUID = function randomUUID() {
  const bytes = new Uint8Array(16);
  for (let i = 0; i < 16; i += 1) bytes[i] = Math.floor(Math.random() * 256);
  bytes[6] = (bytes[6] & 0x0f) | 0x40;
  bytes[8] = (bytes[8] & 0x3f) | 0x80;
  let hex = "";
  for (let i = 0; i < 16; i += 1) hex += HEX[bytes[i] >> 4] + HEX[bytes[i] & 15];
  return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
};