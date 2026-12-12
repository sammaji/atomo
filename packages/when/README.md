# @atomo/when

The shell's copy of the when-clause engine: `crates/atomo-when` compiled
to `wasm32-unknown-unknown` (`crates/atomo-when-wasm`, raw C ABI, no imports) and
wrapped in a small TS API.

```ts
import { loadWhenEngine } from "@atomo/when";
import wasmUrl from "@atomo/when/wasm/atomo_when.wasm?url";

const when = await loadWhenEngine(new URL(wasmUrl, location.href));
const p = when.compile("selection.count >= 1 && !pane.location.isVirtual");
when.setContext({ "selection.count": 2, "pane.location.isVirtual": false });
when.eval(p); // true
```

The webview CSP needs `'wasm-unsafe-eval'` in `script-src`.

## Rebuilding the wasm

`wasm/atomo_when.wasm` is committed so building the shell doesn't need a Rust
wasm toolchain. After changing either crate:

```sh
rustup target add wasm32-unknown-unknown   # once
pnpm --dir packages/when build:wasm
pnpm --dir packages/when test              # parity with crates/atomo-when/tests/cases.json
```
