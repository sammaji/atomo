// The DOM polyfill a sandbox worker needs before any remote element class is
// defined or React DOM loads: Remote DOM's `Window`, plus the few
// globals React DOM checks. Imported first by `@atomo/ui/remote` and by the
// sandbox runtime of `@atomo/sdk`, whichever the bundle evaluates first.

import "@remote-dom/core/polyfill";
import "@remote-dom/react/polyfill";
