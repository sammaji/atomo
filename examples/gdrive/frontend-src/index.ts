// The frontend half: commands to sign in to Google, open the drive and sign
// out. The WASM backend serves `gdrive://` but cannot start a sign-in: that
// must come from a command the user runs, which is handled here.
//
// It also keeps the context key `plugin.example.gdrive.signedIn` current, so
// the sidebar shows the drive's folders once signed in and "Sign in…" before.
// Signing in from the settings page doesn't tell the plugin, so the key is
// checked again (at most every few seconds) whenever the user moves around.
//
// Bundle: node ../../packages/sdk/build/bundle-sandbox.mjs frontend-src/index.ts frontend/index.js

import { AtomoError, definePlugin, type PluginContext } from "@atomo/sdk";

const PROVIDER = "google";
const MY_DRIVE = "gdrive:///My%20Drive/";
const SIGNED_IN_KEY = "signedIn";
const RECHECK_MS = 3000;

function explain(ctx: PluginContext, title: string, e: unknown): void {
  const detail = e instanceof AtomoError || e instanceof Error ? e.message : String(e);
  ctx.ui.notify({ kind: "error", message: title, detail });
}

function signInTracker(ctx: PluginContext) {
  let lastCheck = 0;
  let known: boolean | null = null;
  const publish = (signedIn: boolean) => {
    if (signedIn === known) return;
    known = signedIn;
    void ctx.context.set(SIGNED_IN_KEY, signedIn).catch((e: unknown) => ctx.log.warn("could not publish the sign-in state", e));
  };
  const check = async () => {
    lastCheck = Date.now();
    try {
      publish((await ctx.auth.status(PROVIDER)).signedIn);
    } catch (e) {
      ctx.log.debug("auth.status failed", e);
    }
  };
  const maybeCheck = () => {
    if (Date.now() - lastCheck >= RECHECK_MS) void check();
  };
  return { publish, check, maybeCheck };
}

export default definePlugin({
  activate(ctx) {
    const signIn = signInTracker(ctx);
    void signIn.check();
    ctx.track(ctx.workbench.onDidChange(() => signIn.maybeCheck()));

    ctx.commands.register("example.gdrive.connect", async () => {
      try {
        const { account } = await ctx.auth.authorize(PROVIDER);
        signIn.publish(true);
        ctx.ui.notify({ kind: "success", message: "Connected to Google Drive", detail: account });
        await ctx.workbench.navigate(MY_DRIVE);
      } catch (e) {
        explain(ctx, "Could not connect to Google Drive", e);
      }
    });

    ctx.commands.register("example.gdrive.open", async () => {
      const { signedIn } = await ctx.auth.status(PROVIDER);
      signIn.publish(signedIn);
      if (!signedIn) {
        await ctx.commands.execute("example.gdrive.connect");
        return;
      }
      await ctx.workbench.navigate(MY_DRIVE);
    });

    ctx.commands.register("example.gdrive.disconnect", async () => {
      try {
        await ctx.auth.signOut(PROVIDER);
        signIn.publish(false);
        ctx.ui.notify({ kind: "info", message: "Disconnected from Google Drive" });
      } catch (e) {
        explain(ctx, "Could not disconnect from Google Drive", e);
      }
    });
  },
});
