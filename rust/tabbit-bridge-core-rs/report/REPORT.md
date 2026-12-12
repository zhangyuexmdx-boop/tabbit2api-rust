## `tabbit-bridge-core-rs` in Rust

![tabbit-bridge-core-rs report card](card.svg)

| | |
| --- | --- |
| Unit | `src/tabbit-bridge-core.js` (TypeScript/JavaScript) |
| Comparison | exact |
| Recorded cases matched | 147 / 147 |
| Speedup, call included | 4.8x slower (geometric mean) |
| Fallback to the original | 0.0% (0 of 147 recorded cases) |
| Switched on | off |
| End state | not chosen |

Note: error messages not compared: 31 recorded errors checked by class only ('record --messages' compares the text too)

| Function | Cases | Original per call | Rust per call | Speedup |
| --- | ---: | ---: | ---: | ---: |
| `isGatewayModelAllowed` | 22 | 2.2 µs | 2.5 µs | 1.1x slower |
| `filterAllowedGatewayModels` | 14 | 30.8 µs | 36.3 µs | 1.2x slower |
| `normalizeRequestedModelId` | 25 | 100 ns | 1.5 µs | 15x slower |
| `toGatewayModelId` | 22 | 76 ns | 1.2 µs | 16x slower |
| `buildGatewayCatalogBundle` | 20 | 42.9 µs | 284.8 µs | 6.6x slower |
| `priorityRouteAttempts` | 19 | 43.7 µs | 191.0 µs | 4.4x slower |
| `classifyAttemptFailure` | 25 | 4.4 µs | 30.9 µs | 7.0x slower |

### Kept in TypeScript/JavaScript

| Export | Where | Reason |
| --- | --- | --- |
| `resolveRoutePlan` | `src/tabbit-bridge-core.js:441` | reads the environment ('process.env'): the recording would hold this machine's value |

Measured with `rust-anything report` on x86_64, 36 cores, Windows: `diff` replays every recorded case, `bench` times them on both sides as callers call them. Reproduce: `rust-anything diff` and `rust-anything bench` in the crate folder.
