## `models-rs` in Rust

![models-rs report card](card.svg)

| | |
| --- | --- |
| Unit | `src/models.js` (TypeScript/JavaScript) |
| Comparison | exact |
| Recorded cases matched | 98 / 98 |
| Speedup, call included | 18x slower (geometric mean) |
| Fallback to the original | 0.0% (0 of 98 recorded cases) |
| Switched on | off |
| End state | not chosen |

| Function | Cases | Original per call | Rust per call | Speedup |
| --- | ---: | ---: | ---: | ---: |
| `resolveAnthropicModelAlias` | 21 | 41 ns | 925 ns | 22x slower |
| `normalizeAnthropicRequestedModel` | 19 | 45 ns | 1.1 µs | 24x slower |
| `mapGatewayModelsToOpenAi` | 25 | 21.6 µs | 30.3 µs | 1.4x slower |
| `mapGatewayModelsToAnthropic` | 15 | 76 ns | 7.6 µs | 101x slower |
| `getAnthropicModelById` | 18 | 47 ns | 1.0 µs | 22x slower |

Measured with `rust-anything report` on x86_64, 36 cores, Windows: `diff` replays every recorded case, `bench` times them on both sides as callers call them. Reproduce: `rust-anything diff` and `rust-anything bench` in the crate folder.
