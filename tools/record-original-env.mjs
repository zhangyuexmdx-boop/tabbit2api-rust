// Records the original JS: the rust-anything enable blocks and the manual native
// boundary both fall back to the original implementations under this env.
process.env.RUST_ANYTHING_MODE = "old";
process.env.RUST_ANYTHING_UNIT_OPENAI_CHAT = "original";
process.env.RUST_ANYTHING_UNIT_HTTP_UTILS = "original";
