import { fileURLToPath } from "node:url";
import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

const here = (p: string) => fileURLToPath(new URL(p, import.meta.url));
const repo = here("../..");

// Tauri expects a fixed port and must see Rust errors in the terminal.
// In-realm plugin halves live in ../../plugins/*/frontend and are bundled
// here (code-split per plugin); they import only @atomo/sdk, @atomo/ui and React.
export default defineConfig({
  plugins: [react(), tailwindcss()],
  clearScreen: false,
  resolve: {
    alias: {
      "@atomo/sdk/sandbox-protocol": here("../sdk/src/sandbox/protocol.ts"),
      // The sandbox faces: only tests load them in the shell's realm.
      "@atomo/sdk/sandbox": here("../sdk/src/sandbox/index.ts"),
      "@atomo/sdk": here("../sdk/src/index.ts"),
      "@atomo/ui/styles.css": here("../ui/src/styles.css"),
      "@atomo/ui/remote-spec": here("../ui/src/remote/spec.ts"),
      "@atomo/ui/remote-host": here("../ui/src/remote/host.tsx"),
      "@atomo/ui/remote": here("../ui/src/remote/index.tsx"),
      "@atomo/ui": here("../ui/src/index.ts"),
    },
    // Plugin files resolve bare imports from outside this package: one React.
    dedupe: ["react", "react-dom"],
  },
  server: { port: 1420, strictPort: true, fs: { allow: [repo] } },
  build: {
    // WKWebView on macOS 12+/Safari 15, WebView2 (Chromium), WebKitGTK 2.36+.
    target: ["es2022", "safari15", "chrome105"],
    sourcemap: true,
    // The code editor's chunk (CodeMirror with Markdown and the languages it
    // embeds) is over the default; it loads only when an editor is shown.
    chunkSizeWarningLimit: 600,
  },
  test: {
    dir: repo,
    include: [
      "packages/shell/src/**/*.test.{ts,tsx}",
      "packages/sdk/src/**/*.test.{ts,tsx}",
      "packages/ui/src/**/*.test.{ts,tsx}",
      "plugins/*/frontend/**/*.test.{ts,tsx}",
    ],
    exclude: ["**/node_modules/**"],
  },
});
