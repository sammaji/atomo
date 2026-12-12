import { defineConfig } from "vitest/config";

// Tests render the tab the way the sandbox does: `@atomo/ui` is the remote face.
export default defineConfig({
  resolve: { alias: [{ find: /^@atomo\/ui$/, replacement: "@atomo/ui/remote" }] },
});
