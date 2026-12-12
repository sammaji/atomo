// Atomo sandbox frame bootstrap. Served as
// `atomo-plugin://<plugin>/__sandbox.js` into `<iframe sandbox="allow-scripts">`:
// an opaque origin with no IPC, no app storage and (by the document's CSP) no
// network. It holds no plugin code. On `load` it starts the plugin's dedicated
// worker from a `blob:` URL made of the worker loader (`ATOMO_WORKER_LOADER`,
// prepended by the protocol handler) and the bundle the host hands over, and
// passes the host's MessagePort straight through to the worker: plugin
// traffic never flows through this frame. `terminate` is a hard kill.
//
// Control messages (host ⇄ frame, on the port from `atomo.sandbox.init`):
//   host → frame: load {code, init, name} + [port], terminate
//   frame → host: ready {workers, error}, spawned, started, failed {error}, spawnFailed {error},
//                 workerError {error}
// Plain ES2020, no imports.

/* eslint-disable */
/* global ATOMO_WORKER_LOADER */
(function atomoFrameBootstrap() {
  "use strict";
  var loader = typeof ATOMO_WORKER_LOADER === "string" ? ATOMO_WORKER_LOADER : "";
  var control = null;
  var worker = null;
  var blobUrl = null;

  function send(m) {
    if (control) control.postMessage(m);
  }

  function revoke() {
    if (blobUrl) URL.revokeObjectURL(blobUrl);
    blobUrl = null;
  }

  function load(m, port) {
    if (worker) return send({ type: "failed", error: "already loaded" });
    try {
      blobUrl = URL.createObjectURL(new Blob([loader, "\n", String(m.code)], { type: "text/javascript" }));
      worker = new Worker(blobUrl, { type: "module", name: String(m.name || "plugin") });
    } catch (err) {
      revoke();
      worker = null;
      return send({ type: "spawnFailed", error: String((err && (err.name + ": " + err.message)) || err) });
    }
    worker.onmessage = function (ev) {
      revoke();
      var d = ev.data;
      // Only the loader's control vocabulary is relayed, as plain data.
      if (!d || typeof d !== "object") return;
      if (d.type === "started" || d.type === "waiting") send({ type: d.type });
      else if (d.type === "failed") send({ type: "failed", error: String(d.error) });
    };
    worker.onerror = function (ev) {
      revoke();
      if (ev && ev.preventDefault) ev.preventDefault();
      send({ type: "workerError", error: String((ev && ev.message) || "worker error") });
    };
    worker.postMessage({ type: "load", init: m.init }, port ? [port] : []);
    send({ type: "spawned" });
  }

  function onControl(e) {
    var m = e.data;
    if (!m || typeof m !== "object") return;
    if (m.type === "load") load(m, e.ports && e.ports[0]);
    else if (m.type === "terminate") {
      if (worker) worker.terminate();
      worker = null;
      revoke();
    }
  }

  // Can this engine start a module worker from a blob: URL in an opaque-origin
  // frame? The host falls back to a shell-created worker if not.
  function canSpawnWorkers() {
    return new Promise(function (resolve) {
      var url = null;
      var w = null;
      var done = function (ok, error) {
        if (url) URL.revokeObjectURL(url);
        if (w) w.terminate();
        resolve({ ok: ok, error: error });
      };
      var t = setTimeout(function () { done(false, "timeout"); }, 3000);
      try {
        url = URL.createObjectURL(new Blob(["postMessage(1)"], { type: "text/javascript" }));
        w = new Worker(url, { type: "module" });
        w.onmessage = function () { clearTimeout(t); done(true, null); };
        w.onerror = function (ev) { clearTimeout(t); if (ev && ev.preventDefault) ev.preventDefault(); done(false, String((ev && ev.message) || "error event")); };
      } catch (err) {
        clearTimeout(t);
        done(false, String((err && (err.name + ": " + err.message)) || err));
      }
    });
  }

  function onInit(e) {
    if (e.source !== window.parent) return;
    var d = e.data;
    if (!d || d.type !== "atomo.sandbox.init" || !e.ports || e.ports.length !== 1) return;
    window.removeEventListener("message", onInit);
    control = e.ports[0];
    control.onmessage = onControl;
    canSpawnWorkers().then(function (r) { send({ type: "ready", workers: r.ok, error: r.error }); });
  }

  window.addEventListener("message", onInit);
  window.parent.postMessage({ type: "atomo.sandbox.hello" }, "*");
})();
