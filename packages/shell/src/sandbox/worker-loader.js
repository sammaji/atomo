// Atomo sandbox worker loader. Prepended to a plugin's single-file ESM
// bundle; the result is the module script of the plugin's dedicated worker,
// created from a `blob:` URL by the sandbox frame (or, on the fallback path,
// by the shell). It runs before any plugin code:
//
// 1. Tames the global scope: network, storage and nested-worker APIs are
//    removed (defense in depth; in the frame path the opaque origin and the
//    frame's CSP already deny them, on the fallback path this is the guard).
// 2. Installs the registration hook `definePlugin` (from `@atomo/sdk/sandbox`)
//    calls during module evaluation.
// 3. Waits for the host's `load` message carrying the plugin's MessagePort,
//    then starts the plugin on it.
//
// Plain ES2020, no imports: served verbatim by the `atomo-plugin` protocol.

/* eslint-disable */
(function atomoWorkerLoader() {
  "use strict";
  var g = globalThis;
  var post = g.postMessage.bind(g);
  var listen = g.addEventListener.bind(g);
  var originals = {
    fetch: g.fetch,
    XMLHttpRequest: g.XMLHttpRequest,
    WebSocket: g.WebSocket,
    EventSource: g.EventSource,
    indexedDB: g.indexedDB,
    caches: g.caches,
    Worker: g.Worker,
    importScripts: g.importScripts,
    BroadcastChannel: g.BroadcastChannel,
    storage: g.navigator && g.navigator.storage,
  };
  var TAMED = [
    "fetch", "XMLHttpRequest", "WebSocket", "WebSocketStream", "EventSource", "WebTransport",
    "indexedDB", "caches", "BroadcastChannel", "Worker", "SharedWorker", "importScripts",
    "RTCPeerConnection", "webkitRTCPeerConnection", "FileSystemHandle", "FileSystemDirectoryHandle",
    "__TAURI_INTERNALS__", "__TAURI__", "__TAURI_IPC__", "ipc",
  ];
  var NAVIGATOR_TAMED = ["storage", "serviceWorker", "locks", "sendBeacon"];

  function remove(target, name) {
    for (var o = target; o; o = Object.getPrototypeOf(o)) {
      var d = Object.getOwnPropertyDescriptor(o, name);
      if (!d) continue;
      try {
        if (d.configurable) delete o[name];
        else if (d.writable) o[name] = undefined;
      } catch (e) {}
    }
    try {
      if (target[name] !== undefined) Object.defineProperty(target, name, { value: undefined, configurable: false, writable: false });
    } catch (e) {}
  }
  for (var i = 0; i < TAMED.length; i++) remove(g, TAMED[i]);
  if (g.navigator) for (var j = 0; j < NAVIGATOR_TAMED.length; j++) remove(g.navigator, NAVIGATOR_TAMED[j]);

  var REGISTER = Symbol.for("atomo.sandbox.register");
  var start = null;
  var pending = null;
  var launched = false;

  function launch() {
    if (launched || !start || !pending) return;
    launched = true;
    try {
      start(pending.port, pending.init);
      post({ type: "started" });
    } catch (err) {
      post({ type: "failed", error: String((err && err.message) || err) });
    }
  }

  Object.defineProperty(g, REGISTER, {
    value: function (fn) {
      if (start || typeof fn !== "function") return;
      start = fn;
      launch();
    },
    configurable: false,
    writable: false,
    enumerable: false,
  });

  listen("message", function (e) {
    var m = e.data;
    if (!m || typeof m !== "object") return;
    if (m.type === "load" && !pending && e.ports && e.ports.length === 1) {
      pending = { port: e.ports[0], init: m.init };
      if (start) launch();
      else post({ type: "waiting" });
    }
  });
})();
