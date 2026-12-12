// The whole shell UI: the root layout (a plugin) and the overlay layer above
// it. Everything else is contributed by plugins.

import { lazy, Suspense } from "react";
import { UiProvider } from "@atomo/ui";
import { RootLayout } from "./host/render";
import type { Shell } from "./shell";

// Menus, dialogs and toasts are not needed for the first paint.
const OverlayLayer = lazy(() => import("./host/overlayLayer").then((m) => ({ default: m.OverlayLayer })));

export function App({ shell }: { shell: Shell }) {
  return (
    <UiProvider>
      <div className="flex h-full min-h-0 flex-col">
        <RootLayout shell={shell} />
      </div>
      <Suspense fallback={null}>
        <OverlayLayer shell={shell} />
      </Suspense>
    </UiProvider>
  );
}
