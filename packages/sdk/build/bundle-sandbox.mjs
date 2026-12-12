#!/usr/bin/env node
// Bundle a sandboxed frontend half: one
// self-contained ESM file, no imports, with `@atomo/sdk` resolved to its
// sandbox runtime and `@atomo/ui` to its remote face, so
// the plugin's source is the same as an in-realm plugin's.
//
//   atomo-sandbox-bundle [entry=src/index.tsx] [outfile=frontend/index.js] [--dev]

import { build } from "esbuild";
import { fileURLToPath } from "node:url";
import path from "node:path";

const args = process.argv.slice(2).filter((a) => !a.startsWith("--"));
const dev = process.argv.includes("--dev");
const entry = path.resolve(args[0] ?? "src/index.tsx");
const outfile = path.resolve(args[1] ?? "frontend/index.js");
const sdkSandbox = fileURLToPath(new URL("../src/sandbox/index.ts", import.meta.url));
const sdkDir = fileURLToPath(new URL("..", import.meta.url));

/** Resolve from the plugin first, then from the SDK (plugins outside the
 * Atomo workspace need no `node_modules` of their own to build). */
async function resolveEither(b, path, a) {
  const own = await b.resolve(path, { resolveDir: a.resolveDir, kind: a.kind });
  if (!own.errors.length) return own;
  const sdk = await b.resolve(path, { resolveDir: sdkDir, kind: a.kind });
  return sdk.errors.length ? own : sdk;
}

/** The two faces: same imports, sandbox implementations. */
const sandboxFaces = {
  name: "atomo-sandbox-faces",
  setup(b) {
    b.onResolve({ filter: /^@atomo\/sdk$/ }, () => ({ path: sdkSandbox }));
    b.onResolve({ filter: /^@atomo\/ui$/ }, (a) => resolveEither(b, "@atomo/ui/remote", a));
    // One React for the plugin, the SDK runtime and the remote components:
    // a plugin's own copy (another node_modules) would break hooks.
    b.onResolve({ filter: /^react(-dom)?(\/.*)?$/ }, (a) => (a.resolveDir.startsWith(sdkDir) || a.pluginData === "atomo-react" ? undefined : b.resolve(a.path, { resolveDir: sdkDir, kind: a.kind, pluginData: "atomo-react" })));
    // In-realm-only modules have no meaning in a worker.
    b.onResolve({ filter: /\.css$/ }, (a) => ({ path: a.path, namespace: "atomo-empty" }));
    b.onLoad({ filter: /.*/, namespace: "atomo-empty" }, () => ({ contents: "", loader: "js" }));
  },
};

// esbuild prints its own diagnostics (logLevel); a failed build exits 1 without a stack trace.
const result = await build({
  entryPoints: [entry],
  outfile,
  bundle: true,
  format: "esm",
  platform: "browser",
  target: ["es2022", "safari15", "chrome105"],
  jsx: "automatic",
  minify: !dev,
  sourcemap: dev ? "inline" : false,
  legalComments: "none",
  define: { "process.env.NODE_ENV": JSON.stringify(dev ? "development" : "production") },
  plugins: [sandboxFaces],
  metafile: true,
  logLevel: "warning",
}).catch(() => process.exit(1));

const bytes = Object.values(result.metafile.outputs)[0]?.bytes ?? 0;
console.log(`${path.relative(process.cwd(), outfile)}  ${(bytes / 1024).toFixed(1)} KiB`);
